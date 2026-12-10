//! Unit tests of the regular expression engine. One group of tests for each feature.

use super::charset::{contains, scf, upper_canon};
use super::tables::PROPERTIES;
use super::*;

fn u16s(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn re(pattern: &str, flags: &str) -> Regex {
    let f = Flags::parse(&u16s(flags)).expect("flags");
    Regex::new(&u16s(pattern), f).unwrap_or_else(|e| panic!("/{pattern}/{flags}: {e:?}"))
}

fn err(pattern: &str, flags: &str) -> RegexError {
    let f = Flags::parse(&u16s(flags)).expect("flags");
    match Regex::new(&u16s(pattern), f) {
        Ok(_) => panic!("/{pattern}/{flags} must be an error"),
        Err(e) => e,
    }
}

fn syntax(pattern: &str, flags: &str) {
    assert!(matches!(err(pattern, flags), RegexError::Syntax(_)), "/{pattern}/{flags}");
}

fn find16(pattern: &str, flags: &str, input: &[u16]) -> Option<Captures> {
    let mut budget = 10_000_000;
    re(pattern, flags).find_from(input, 0, &mut budget).expect("budget")
}

/// The first match, as the text of each group. `None` for a group without a capture.
fn find(pattern: &str, flags: &str, input: &str) -> Option<Vec<Option<String>>> {
    let input = u16s(input);
    find16(pattern, flags, &input)
        .map(|caps| caps.iter().map(|c| c.map(|(s, e)| String::from_utf16_lossy(&input[s..e]))).collect())
}

/// The text of the full match.
fn m(pattern: &str, flags: &str, input: &str) -> Option<String> {
    find(pattern, flags, input).map(|c| c[0].clone().unwrap())
}

fn groups(pattern: &str, flags: &str, input: &str) -> Vec<Option<String>> {
    find(pattern, flags, input).unwrap_or_else(|| panic!("/{pattern}/{flags} must match {input:?}"))
}

fn some(items: &[&str]) -> Vec<Option<String>> {
    items.iter().map(|s| Some(s.to_string())).collect()
}

fn yes(pattern: &str, flags: &str, input: &str) {
    assert!(m(pattern, flags, input).is_some(), "/{pattern}/{flags} must match {input:?}");
}

fn no(pattern: &str, flags: &str, input: &str) {
    assert!(m(pattern, flags, input).is_none(), "/{pattern}/{flags} must not match {input:?}");
}

#[test]
fn flags() {
    let f = Flags::parse(&u16s("dgimsuy")).unwrap();
    assert!(f.has_indices && f.global && f.ignore_case && f.multiline && f.dot_all && f.unicode && f.sticky);
    assert!(!f.unicode_sets);
    assert!(Flags::parse(&u16s("gg")).is_err());
    assert!(Flags::parse(&u16s("x")).is_err());
    assert!(Flags::parse(&u16s("uv")).is_err());
    assert!(Flags::parse(&u16s("v")).unwrap().unicode_sets);
}

#[test]
fn literals_and_alternatives() {
    assert_eq!(m("abc", "", "xxabcxx").as_deref(), Some("abc"));
    assert_eq!(m("a|ab", "", "ab").as_deref(), Some("a"));
    assert_eq!(m("ab|a", "", "ab").as_deref(), Some("ab"));
    assert_eq!(m("", "", "abc").as_deref(), Some(""));
    assert_eq!(m("a||b", "", "b").as_deref(), Some(""));
    no("abc", "", "ab");
}

#[test]
fn exec_at_does_not_scan() {
    let r = re("b", "");
    let input = u16s("ab");
    let mut budget = 1000;
    assert_eq!(r.exec_at(&input, 0, &mut budget), Ok(None));
    assert_eq!(r.exec_at(&input, 1, &mut budget), Ok(Some(vec![Some((1, 2))])));
    assert_eq!(r.exec_at(&input, 3, &mut budget), Ok(None));
    assert_eq!(re("", "").exec_at(&input, 2, &mut budget), Ok(Some(vec![Some((2, 2))])));
}

#[test]
fn quantifiers() {
    assert_eq!(m("a*", "", "aaab").as_deref(), Some("aaa"));
    assert_eq!(m("a*?", "", "aaab").as_deref(), Some(""));
    assert_eq!(m("a+?", "", "aaab").as_deref(), Some("a"));
    assert_eq!(m("a+?b", "", "aaab").as_deref(), Some("aaab"));
    assert_eq!(m("a?", "", "b").as_deref(), Some(""));
    assert_eq!(m("a{2}", "", "aaaa").as_deref(), Some("aa"));
    assert_eq!(m("a{2,}", "", "aaaa").as_deref(), Some("aaaa"));
    assert_eq!(m("a{2,3}", "", "aaaa").as_deref(), Some("aaa"));
    assert_eq!(m("a{2,3}?", "", "aaaa").as_deref(), Some("aa"));
    assert_eq!(m("a{0}b", "", "ab").as_deref(), Some("b"));
    assert_eq!(m("(?:ab){2,3}", "", "abababab").as_deref(), Some("ababab"));
    assert_eq!(m("(?:ab)+?c", "", "ababc").as_deref(), Some("ababc"));
    assert_eq!(m(".*b", "", "aabab").as_deref(), Some("aabab"));
    assert_eq!(m("[ab]*?c", "", "abac").as_deref(), Some("abac"));
    assert_eq!(m("x{1000}", "", &"x".repeat(1000)).map(|s| s.len()), Some(1000));
    no("a{3}", "", "aa");
    no("(?:ab){3}", "", "abab");
}

#[test]
fn quantifier_rules_of_the_specification() {
    // The examples of the notes in 22.2.2.3.
    assert_eq!(groups("a[a-z]{2,4}", "", "abcdefghi"), some(&["abcde"]));
    assert_eq!(groups("a[a-z]{2,4}?", "", "abcdefghi"), some(&["abc"]));
    assert_eq!(groups("(aa|aabaac|ba|b|c)*", "", "aabaac"), some(&["aaba", "ba"]));
    // Each iteration clears the captures of the atom.
    assert_eq!(groups("(z)((a+)?(b+)?(c))*", "", "zaacbbbcac"), vec![
        Some("zaacbbbcac".into()),
        Some("z".into()),
        Some("ac".into()),
        Some("a".into()),
        None,
        Some("c".into())
    ]);
    // An iteration that matches the empty string stops the loop.
    assert_eq!(groups("(a*)*", "", "b"), vec![Some("".into()), None]);
    assert_eq!(groups("(a*)b\\1+", "", "baaaac"), some(&["b", ""]));
    assert_eq!(groups("(?:a*)*b", "", "aab"), some(&["aab"]));
    assert_eq!(groups("(a?)??b", "", "ab"), some(&["ab", "a"]));
    assert_eq!(groups("(?:(a)|b)+", "", "ab"), vec![Some("ab".into()), None]);
    // The required iterations can match the empty string.
    assert_eq!(groups("(a|){3}", "", "a"), some(&["a", ""]));
    assert_eq!(groups("(){2,5}x", "", "x"), some(&["x", ""]));
}

#[test]
fn captures_and_names() {
    assert_eq!(groups("(a)(b)?(c)", "", "ac"), vec![Some("ac".into()), Some("a".into()), None, Some("c".into())]);
    assert_eq!(groups("((a)|(b))+", "", "ab"), vec![Some("ab".into()), Some("b".into()), None, Some("b".into())]);
    let r = re("(?<year>\\d{4})-(?<month>\\d\\d)|(x)", "");
    assert_eq!(r.capture_count(), 3);
    assert_eq!(r.group_names(), &[("year".to_string(), 1), ("month".to_string(), 2)]);
    assert_eq!(groups("(?<a>x)\\k<a>", "", "xx"), some(&["xx", "x"]));
    // A reference before the group.
    assert_eq!(groups("\\k<a>(?<a>x)", "", "x"), some(&["x", "x"]));
    // Escapes and astral characters in names.
    assert_eq!(re("(?<\\u0061b>.)", "").group_names()[0].0, "ab");
    assert_eq!(re("(?<\\u{1d4d1}>.)", "").group_names()[0].0, "\u{1d4d1}");
    assert_eq!(re("(?<\\ud835\\udcd1>.)", "").group_names()[0].0, "\u{1d4d1}");
    assert_eq!(re("(?<\u{1d4d1}>.)", "").group_names()[0].0, "\u{1d4d1}");
    assert_eq!(re("(?<$_\u{200c}>.)", "u").group_names()[0].0, "$_\u{200c}");
}

#[test]
fn duplicate_named_groups() {
    let r = re("(?<y>\\d{4})-\\d\\d|\\d\\d-(?<y>\\d{4})", "");
    assert_eq!(r.group_names(), &[("y".to_string(), 1), ("y".to_string(), 2)]);
    assert_eq!(groups("(?<y>\\d{4})-\\d\\d|\\d\\d-(?<y>\\d{4})", "", "12-2024"), vec![
        Some("12-2024".into()),
        None,
        Some("2024".into())
    ]);
    assert_eq!(groups("(?:(?<a>x)|(?<a>y))\\k<a>", "", "yy"), vec![Some("yy".into()), None, Some("y".into())]);
    no("(?:(?<a>x)|(?<a>y))\\k<a>", "", "xy");
    syntax("(?<a>x)(?<a>y)", "");
    syntax("(?<a>x)|(?:b(?<a>y)(?<a>z))", "");
    syntax("(?<a>(?<a>x))", "");
    re("(?:(?<a>x)|(?<a>y))(?<b>z)|(?<b>w)", "");
}

#[test]
fn backreferences() {
    assert_eq!(m("(a+)b\\1", "", "aabaa").as_deref(), Some("aabaa"));
    assert_eq!(m("(a)\\1", "i", "aA").as_deref(), Some("aA"));
    no("(a)\\1", "", "aA");
    // A reference to a group without a capture matches the empty string.
    assert_eq!(m("(?:(a)|b)\\1c", "", "bc").as_deref(), Some("bc"));
    assert_eq!(m("\\1(a)", "", "a").as_deref(), Some("a"));
    assert_eq!(m("(a\\1)", "", "a").as_deref(), Some("a"));
    assert_eq!(m("(\u{1F600})\\1", "u", "\u{1F600}\u{1F600}").as_deref(), Some("\u{1F600}\u{1F600}"));
    assert_eq!(m("(\u{10400})\\1", "ui", "\u{10400}\u{10428}").as_deref(), Some("\u{10400}\u{10428}"));
    syntax("\\1", "u");
    syntax("(a)\\2", "u");
    syntax("\\k<a>", "u");
    syntax("(?<a>.)\\k<b>", "");
    syntax("(?<a>.)\\k", "");
}

#[test]
fn assertions() {
    assert_eq!(m("^b", "m", "a\nb").as_deref(), Some("b"));
    no("^b", "", "a\nb");
    assert_eq!(m("a$", "m", "a\nb").as_deref(), Some("a"));
    no("a$", "", "a\nb");
    yes("a$", "m", "a\u{2028}b");
    assert_eq!(m("\\bfoo\\b", "", "a foo b").as_deref(), Some("foo"));
    no("\\bfoo\\b", "", "afoob");
    assert_eq!(m("\\Boo\\B", "", "foob").as_deref(), Some("oo"));
    // With u and i, U+017F and U+212A are word characters.
    yes("\\b", "ui", "\u{17F}");
    yes("\\b", "ui", "\u{212A}");
    no("\\b", "i", "\u{17F}");
    no("\\b", "u", "\u{17F}");
    syntax("^*", "");
    syntax("\\b+", "");
    syntax("$?", "u");
}

#[test]
fn lookahead() {
    assert_eq!(m("a(?=b)", "", "acab").as_deref(), Some("a"));
    assert_eq!(find16("a(?=b)", "", &u16s("acab")).unwrap()[0], Some((2, 3)));
    assert_eq!(m("a(?!b)", "", "abac").as_deref(), Some("a"));
    assert_eq!(find16("a(?!b)", "", &u16s("abac")).unwrap()[0], Some((2, 3)));
    // The examples of the notes in 22.2.2.4.
    assert_eq!(groups("(?=(a+))", "", "baaabac"), some(&["", "aaa"]));
    assert_eq!(groups("(?=(a+))a*b\\1", "", "baaabac"), some(&["aba", "a"]));
    assert_eq!(groups("(.*?)a(?!(a+)b\\2c)\\2(.*)", "", "baaabaac"), vec![
        Some("baaabaac".into()),
        Some("ba".into()),
        None,
        Some("abaac".into())
    ]);
    // A lookahead is atomic.
    no("(?=(a+))a*b\\1", "", "aab");
    // Annex B: a quantifier can follow a lookahead without the u flag.
    assert_eq!(m("(?=a)*a", "", "a").as_deref(), Some("a"));
    assert_eq!(m("(?=a){2}a", "", "a").as_deref(), Some("a"));
    syntax("(?=a)*", "u");
    syntax("(?!a)+", "v");
}

#[test]
fn lookbehind() {
    assert_eq!(m("(?<=a)b", "", "bab").as_deref(), Some("b"));
    assert_eq!(find16("(?<=a)b", "", &u16s("bab")).unwrap()[0], Some((2, 3)));
    assert_eq!(find16("(?<!a)b", "", &u16s("abb")).unwrap()[0], Some((2, 3)));
    assert_eq!(m("(?<=\\$)\\d+(?:\\.\\d*)?", "", "cost $10.50 now").as_deref(), Some("10.50"));
    // The body matches from right to left: the right group takes the characters first.
    assert_eq!(groups("(?<=(\\d+)(\\d+))$", "", "1053"), some(&["", "1", "053"]));
    assert_eq!(groups("(?<=([ab]+)([bc]+))$", "", "abbc"), some(&["", "a", "bbc"]));
    // A reference in a lookbehind to a group at its right.
    assert_eq!(groups("(?<=\\1(a))b", "", "aab"), some(&["b", "a"]));
    no("(?<=\\1(a))b", "", "bab");
    // The reference is at the right of its group, thus it runs first and matches the empty string.
    yes("(?<=(a)\\1)b", "", "cab");
    assert_eq!(m("(?<=a.{2})d", "", "abcd").as_deref(), Some("d"));
    assert_eq!(m("(?<=^[a-c]{3})def", "", "abcdef").as_deref(), Some("def"));
    assert_eq!(m("(?<=a(?=bc)b)c", "", "abc").as_deref(), Some("c"));
    assert_eq!(m("(?<=\u{1F600})x", "u", "\u{1F600}x").as_deref(), Some("x"));
    assert_eq!(m("(?<=^.)x", "u", "\u{1F600}x").as_deref(), Some("x"));
    no("(?<=^.)x", "", "\u{1F600}x");
    assert_eq!(m("(?<=(?:ab|c)+)d", "", "abcabd").as_deref(), Some("d"));
    assert_eq!(m("(?<!abc)\\w\\w\\w", "", "abcdef").as_deref(), Some("abc"));
    syntax("(?<=a)*", "");
    syntax("(?<!a)?", "");
    syntax("(?<a", "");
}

#[test]
fn classes() {
    assert_eq!(m("[a-c]+", "", "xabcdx").as_deref(), Some("abc"));
    assert_eq!(m("[^a-c]+", "", "abxyc").as_deref(), Some("xy"));
    assert_eq!(m("[]", "", "a"), None);
    assert_eq!(m("[^]", "", "\n").as_deref(), Some("\n"));
    assert_eq!(m("[a-]+", "", "-a-").as_deref(), Some("-a-"));
    assert_eq!(m("[-a]+", "", "-a-").as_deref(), Some("-a-"));
    assert_eq!(m("[\\d-x]+", "", "1-x").as_deref(), Some("1-x"));
    assert_eq!(m("[\\b]", "", "\u{8}").as_deref(), Some("\u{8}"));
    assert_eq!(m("[\\]]", "", "]").as_deref(), Some("]"));
    assert_eq!(m("\\d+", "", "ab123").as_deref(), Some("123"));
    assert_eq!(m("\\D+", "", "12ab3").as_deref(), Some("ab"));
    assert_eq!(m("\\w+", "", "-ab_1-").as_deref(), Some("ab_1"));
    assert_eq!(m("\\W+", "", "ab -c").as_deref(), Some(" -"));
    assert_eq!(m("\\s+", "", "a \t\u{FEFF}\u{2028}b").as_deref(), Some(" \t\u{FEFF}\u{2028}"));
    assert_eq!(m("\\S+", "", "  ab ").as_deref(), Some("ab"));
    no("\\s", "", "\u{180E}");
    assert_eq!(m(".+", "", "ab\ncd").as_deref(), Some("ab"));
    assert_eq!(m(".+", "s", "ab\ncd").as_deref(), Some("ab\ncd"));
    no(".", "", "\u{2029}");
    syntax("[b-a]", "");
    syntax("[a", "");
    syntax("[\\d-x]", "u");
    syntax("[a-\\d]", "u");
}

#[test]
fn escapes() {
    assert_eq!(m("\\x41\\u0042\\t", "", "AB\t").as_deref(), Some("AB\t"));
    assert_eq!(m("\\cJ", "", "\n").as_deref(), Some("\n"));
    assert_eq!(m("\\0", "", "\0").as_deref(), Some("\0"));
    assert_eq!(m("\\u{1F600}", "u", "\u{1F600}").as_deref(), Some("\u{1F600}"));
    assert_eq!(m("\\ud83d\\ude00", "u", "\u{1F600}").as_deref(), Some("\u{1F600}"));
    assert_eq!(m("\\/\\.\\*", "u", "/.*").as_deref(), Some("/.*"));
    assert_eq!(m("[\\-]", "u", "-").as_deref(), Some("-"));
    for p in ["\\a", "\\-", "\\x4", "\\u00", "\\c1", "\\c", "\\01", "\\8", "\\u{110000}", "\\u{}", "[\\B]", "[\\1]", "\\p", "\\"] {
        syntax(p, "u");
    }
}

#[test]
fn annex_b() {
    // Identity escapes and incomplete escapes.
    assert_eq!(m("\\a\\-\\_", "", "a-_").as_deref(), Some("a-_"));
    assert_eq!(m("\\x4", "", "x4").as_deref(), Some("x4"));
    assert_eq!(m("\\u00", "", "u00").as_deref(), Some("u00"));
    assert_eq!(m("\\u{2}", "", "uu").as_deref(), Some("uu"));
    assert_eq!(m("\\p{L}", "", "p{L}").as_deref(), Some("p{L}"));
    assert_eq!(m("\\k<a>", "", "k<a>").as_deref(), Some("k<a>"));
    // `\c` without a letter is a literal backslash.
    assert_eq!(m("\\c1", "", "\\c1").as_deref(), Some("\\c1"));
    assert_eq!(m("\\c", "", "\\c").as_deref(), Some("\\c"));
    assert_eq!(m("[\\c1]", "", "\u{11}").as_deref(), Some("\u{11}"));
    assert_eq!(m("[\\c_]", "", "\u{1F}").as_deref(), Some("\u{1F}"));
    assert_eq!(m("[\\c*]+", "", "c\\*").as_deref(), Some("c\\*"));
    // Legacy octal escapes, and decimal escapes that are not references.
    assert_eq!(m("\\101", "", "A").as_deref(), Some("A"));
    assert_eq!(m("\\0101", "", "\u{8}1").as_deref(), Some("\u{8}1"));
    assert_eq!(m("\\477", "", "\u{27}7").as_deref(), Some("\u{27}7"));
    assert_eq!(m("\\8\\9", "", "89").as_deref(), Some("89"));
    assert_eq!(m("(a)\\2", "", "a\u{2}").as_deref(), Some("a\u{2}"));
    assert_eq!(m("[\\101\\8]+", "", "A8").as_deref(), Some("A8"));
    assert_eq!(m("\\08", "", "\08").as_deref(), Some("\08"));
    // Braces and brackets that are not quantifiers or classes.
    assert_eq!(m("a{", "", "a{").as_deref(), Some("a{"));
    assert_eq!(m("a{1", "", "a{1").as_deref(), Some("a{1"));
    assert_eq!(m("a{,2}", "", "a{,2}").as_deref(), Some("a{,2}"));
    assert_eq!(m("x{1}{", "", "x{").as_deref(), Some("x{"));
    assert_eq!(m("}]", "", "}]").as_deref(), Some("}]"));
    for p in ["{1}", "a{1}{2}", "a**", "a{2,1}", "(", ")", "a)", "(?", "(?<a>.)\\k", "(?<a>.)[\\k]", "\\", "?", "x{1}{1,}"] {
        syntax(p, "");
    }
    for p in ["a{", "{", "}", "]", "a{1", "a{,2}"] {
        syntax(p, "u");
    }
}

#[test]
fn ignore_case() {
    assert_eq!(m("abc", "i", "xABcx").as_deref(), Some("ABc"));
    assert_eq!(m("[a-z]+", "i", "ABC").as_deref(), Some("ABC"));
    assert_eq!(m("[^a]", "i", "Ab").as_deref(), Some("b"));
    yes("\u{E9}", "i", "\u{C9}");
    yes("\u{3C3}", "i", "\u{3A3}");
    yes("\u{3C3}", "i", "\u{3C2}");
    // Without u: toUpperCase. A character does not become ASCII, and a mapping to more than one character is not used.
    no("s", "i", "\u{17F}");
    no("k", "i", "\u{212A}");
    no("\u{DF}", "i", "SS");
    no("\u{DF}", "i", "\u{1E9E}");
    yes("\u{1C4}", "i", "\u{1C6}");
    yes("\u{1C5}", "i", "\u{1C6}");
    // With u: simple case folding.
    yes("s", "iu", "\u{17F}");
    yes("k", "iu", "\u{212A}");
    yes("\u{212A}", "iu", "K");
    yes("\u{DF}", "iu", "\u{1E9E}");
    yes("\u{10400}", "iu", "\u{10428}");
    yes("[\u{10400}-\u{10410}]", "iu", "\u{10428}");
    yes("\\w", "iu", "\u{17F}");
    no("\\W", "iu", "\u{17F}");
    no("\\W", "iu", "S");
    no("\\w", "i", "\u{17F}");
    no("\u{130}", "iu", "i");
    no("\u{131}", "iu", "I");
    yes("\u{1FD3}", "iu", "\u{390}");
    yes("\u{AB70}", "iu", "\u{13A0}");
    // A surrogate half does not match when case is ignored without u.
    no("\u{10400}", "i", "\u{10428}");
    // The complement of a property is taken before the case closure.
    yes("\\P{Lu}", "iu", "A");
    no("[^\\P{Lu}]", "iu", "a");
}

#[test]
fn case_tables() {
    assert_eq!(scf(0x41), 0x61);
    assert_eq!(scf(0x1E9E), 0xDF);
    assert_eq!(scf(0x3C2), 0x3C3);
    assert_eq!(scf(0x1F88), 0x1F80);
    assert_eq!(scf(0x1F80), 0x1F80);
    assert_eq!(scf(0x13A0), 0x13A0);
    assert_eq!(scf(0x13F8), 0x13F0);
    assert_eq!(scf(0xABBF), 0x13EF);
    assert_eq!(scf(0xFB05), 0xFB06);
    assert_eq!(scf(0x1C90), 0x10D0);
    assert_eq!(upper_canon(0x61), 0x41);
    assert_eq!(upper_canon(0xDF), 0xDF);
    assert_eq!(upper_canon(0x17F), 0x17F);
    assert_eq!(upper_canon(0x3C2), 0x3A3);
    // Each character that simple case folding changes has the property Changes_When_Casefolded.
    // Each character that folds to a different one is in the same script or in a shared script.
    let table = |name: &str| PROPERTIES[PROPERTIES.binary_search_by(|e| e.0.cmp(name)).unwrap()].1;
    let cwcf = table("Changes_When_Casefolded");
    let cwl = table("Changes_When_Lowercased");
    let cwu = table("Changes_When_Uppercased");
    let mut changed = 0;
    for c in 0..=0x10FFFFu32 {
        let f = scf(c);
        if f != c {
            changed += 1;
            // These three have a canonical decomposition that is already folded.
            let decomposed = matches!(c, 0x1FBE | 0x1FD3 | 0x1FE3);
            assert!(contains(cwcf, c) || decomposed, "U+{c:04X} folds but is not in Changes_When_Casefolded");
            assert_eq!(scf(f), f, "U+{c:04X}: folding must be idempotent");
        } else if contains(cwcf, c) {
            // The character changes only with full case folding or with normalization. It is not uppercase with a simple lowercase.
            assert!(!(contains(cwl, c) && !contains(cwu, c)) || c == 0x130, "U+{c:04X} must fold");
        }
    }
    assert!(changed > 1400, "{changed}");
}

#[test]
fn unicode_mode() {
    let input = u16s("\u{1F600}");
    // Without u, `.` matches one code unit. With u, it matches the pair.
    assert_eq!(find16(".", "", &input).unwrap()[0], Some((0, 1)));
    assert_eq!(find16(".", "u", &input).unwrap()[0], Some((0, 2)));
    assert_eq!(find16("^.$", "u", &input).unwrap()[0], Some((0, 2)));
    assert!(find16("^.$", "", &input).is_none());
    assert_eq!(find16("[\u{1F600}]", "u", &input).unwrap()[0], Some((0, 2)));
    assert_eq!(find16("[^a]", "u", &input).unwrap()[0], Some((0, 2)));
    assert_eq!(find16("\u{1F600}{2}", "u", &u16s("\u{1F600}\u{1F600}")).unwrap()[0], Some((0, 4)));
    // A lone surrogate in the pattern does not match a half of a pair.
    assert!(find16("\\udf06", "u", &u16s("\u{1D306}")).is_none());
    assert_eq!(find16("\\udf06", "", &u16s("\u{1D306}")).unwrap()[0], Some((1, 2)));
    assert_eq!(find16("\\ud834", "u", &[0xD834, 0x61]).unwrap()[0], Some((0, 1)));
    assert_eq!(find16("^[\\ud834\\udf06]$", "u", &u16s("\u{1D306}")).unwrap()[0], Some((0, 2)));
    // A start between the halves of a pair moves to the start of the pair.
    let mut budget = 1000;
    assert_eq!(re(".", "u").exec_at(&input, 1, &mut budget), Ok(Some(vec![Some((0, 2))])));
    assert_eq!(re(".", "").exec_at(&input, 1, &mut budget), Ok(Some(vec![Some((1, 2))])));
    // A greedy loop gives back a full pair.
    assert_eq!(find16(".*\u{1F600}", "u", &u16s("a\u{1F600}\u{1F600}")).unwrap()[0], Some((0, 5)));
    assert_eq!(find16(".*.", "u", &u16s("a\u{1F600}")).unwrap()[0], Some((0, 3)));
    assert_eq!(find16(".*?$", "u", &u16s("a\u{1F600}")).unwrap()[0], Some((0, 3)));
}

#[test]
fn property_escapes() {
    assert_eq!(m("\\p{L}+", "u", "12ab\u{E9}\u{4E2D}3").as_deref(), Some("ab\u{E9}\u{4E2D}"));
    assert_eq!(m("\\p{Lu}+", "u", "abCDe").as_deref(), Some("CD"));
    assert_eq!(m("\\P{L}+", "u", "ab12c").as_deref(), Some("12"));
    assert_eq!(m("\\p{General_Category=Decimal_Number}+", "u", "a\u{661}2").as_deref(), Some("\u{661}2"));
    assert_eq!(m("\\p{gc=Nd}", "u", "a7").as_deref(), Some("7"));
    assert_eq!(m("\\p{Script=Greek}+", "u", "a\u{3B1}\u{3B2}b").as_deref(), Some("\u{3B1}\u{3B2}"));
    assert_eq!(m("\\p{sc=Hira}", "u", "a\u{3042}").as_deref(), Some("\u{3042}"));
    yes("\\p{scx=Hira}", "u", "\u{30FC}");
    no("\\p{sc=Hira}", "u", "\u{30FC}");
    yes("\\p{Script_Extensions=Latin}", "u", "a");
    assert_eq!(m("\\p{ASCII_Hex_Digit}+", "u", "xFFg").as_deref(), Some("FF"));
    assert_eq!(m("\\p{Emoji_Presentation}", "u", "a\u{1F600}").as_deref(), Some("\u{1F600}"));
    yes("\\p{Any}", "u", "\u{10FFFF}");
    no("\\P{Any}", "u", "a");
    yes("[\\p{L}\\d]", "u", "5");
    yes("\\p{Lowercase_Letter}", "iu", "A");
    for p in ["\\p{}", "\\p{L", "\\pL", "\\p{Foo}", "\\p{l}", "\\p{Script}", "\\p{Latin}", "\\p{sc=L}", "\\p{gc=Latin}", "\\p{Block=Basic_Latin}"] {
        syntax(p, "u");
    }
    for p in ["\\p{ASCII=Yes}", "\\p{ L}", "\\p{InGreek}", "\\p{IsLatin}", "\\p{^L}", "\\p{RGI_Emoji}", "\\P{RGI_Emoji}"] {
        syntax(p, "u");
    }
}

#[test]
fn modifiers() {
    assert_eq!(m("a(?i:b)c", "", "aBc").as_deref(), Some("aBc"));
    no("a(?i:b)c", "", "ABc");
    no("a(?i:b)c", "", "aBC");
    assert_eq!(m("a(?-i:b)c", "i", "AbC").as_deref(), Some("AbC"));
    no("a(?-i:b)c", "i", "aBc");
    assert_eq!(m("(?s:.)", "", "\n").as_deref(), Some("\n"));
    no("(?-s:.)", "s", "\n");
    assert_eq!(m("(?m:^b)", "", "a\nb").as_deref(), Some("b"));
    no("(?-m:^b)", "m", "a\nb");
    assert_eq!(m("(?im-s:a.)", "s", "A\nAb").as_deref(), Some("Ab"));
    assert_eq!(m("(?i:(a)\\1)", "", "aA").as_deref(), Some("aA"));
    assert_eq!(m("(?i:[a-c]+)d", "", "aBCd").as_deref(), Some("aBCd"));
    assert_eq!(m("(?i-:a)", "", "A").as_deref(), Some("A"));
    for p in ["(?-:a)", "(?ii:a)", "(?i-i:a)", "(?x:a)", "(?i)", "(?i", "(?i-m-s:a)", "(?u:a)"] {
        syntax(p, "");
    }
}

#[test]
fn v_flag_classes() {
    assert_eq!(m("[\\p{L}--[a-c]]+", "v", "abcdxa").as_deref(), Some("dx"));
    assert_eq!(m("[\\p{L}&&\\p{ASCII}]+", "v", "\u{E9}ab1").as_deref(), Some("ab"));
    assert_eq!(m("[[a-f]&&[d-z]]+", "v", "abcdefg").as_deref(), Some("def"));
    assert_eq!(m("[[a-z]--[b-y]--z]+", "v", "za").as_deref(), Some("a"));
    assert_eq!(m("[a-c[x-z]\\d]+", "v", "-ay1b-").as_deref(), Some("ay1b"));
    assert_eq!(m("[^[a-c]x]+", "v", "axdeb").as_deref(), Some("de"));
    assert_eq!(m("[\\q{abc|d|}]", "v", "abcd").as_deref(), Some("abc"));
    assert_eq!(m("[\\q{ab|abc}x]", "v", "abc").as_deref(), Some("abc"));
    assert_eq!(m("^[\\q{ab|c}]+$", "v", "abcab").as_deref(), Some("abcab"));
    assert_eq!(m("[\\q{ab|c}--\\q{ab}]", "v", "abc").as_deref(), Some("c"));
    assert_eq!(m("[\\q{ab|c}&&\\q{ab|d}]", "v", "cab").as_deref(), Some("ab"));
    assert_eq!(m("[\\&\\-\\!]+", "v", "&-!").as_deref(), Some("&-!"));
    assert_eq!(m("[]", "v", "a"), None);
    assert_eq!(m("[^]", "v", "a").as_deref(), Some("a"));
    assert_eq!(m("(?<=[\\q{abc}])d", "v", "abcd").as_deref(), Some("d"));
    // Case with v: the complement uses folded characters.
    no("\\P{Lu}", "iv", "A");
    no("\\P{Lu}", "iv", "a");
    yes("\\p{Lu}", "iv", "a");
    no("[^\\p{Lu}]", "iv", "a");
    yes("[\\q{ab}]", "iv", "AB");
    yes("[^x]", "iv", "y");
    no("[^x]", "iv", "X");
    no("\\W", "iv", "S");
    no("\\W", "iv", "\u{17F}");
    for p in [
        "[a-]", "[-a]", "[(]", "[a&&&b]", "[a&&b--c]", "[ab&&c]", "[a-z&&b]", "[a--]", "[&&]", "[a|b]", "[!!]", "[a**]", "[^\\q{ab}]",
        "[^[\\q{ab}]]", "\\P{RGI_Emoji}", "[^\\p{RGI_Emoji}]", "[\\q{a]", "[a-\\d]", "[\\d-a]", "[z-a]", "[a", "[[a]", "[\\q]", "]",
    ] {
        syntax(p, "v");
    }
    // These classes cannot contain strings, thus the complement is permitted.
    re("[^\\q{a|b}]", "v");
    re("[^\\q{ab}&&a]", "v");
    re("[^a--\\q{ab}]", "v");
    syntax("[^\\q{ab}--a]", "v");
}

#[test]
fn v_flag_string_properties() {
    let keycap = "1\u{FE0F}\u{20E3}";
    assert_eq!(m("^\\p{Emoji_Keycap_Sequence}$", "v", keycap).as_deref(), Some(keycap));
    assert_eq!(m("\\p{RGI_Emoji_Flag_Sequence}", "v", "x\u{1F1EF}\u{1F1F5}").as_deref(), Some("\u{1F1EF}\u{1F1F5}"));
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    assert_eq!(m("\\p{RGI_Emoji}", "v", family).as_deref(), Some(family));
    assert_eq!(m("^\\p{RGI_Emoji}+$", "v", "\u{1F600}1\u{FE0F}\u{20E3}").as_deref(), Some("\u{1F600}1\u{FE0F}\u{20E3}"));
    assert_eq!(m("[\\p{Emoji_Keycap_Sequence}--\\q{1\u{FE0F}\u{20E3}}]", "v", "1\u{FE0F}\u{20E3}2\u{FE0F}\u{20E3}").as_deref(), Some("2\u{FE0F}\u{20E3}"));
    no("\\p{Emoji_Keycap_Sequence}", "v", "1\u{FE0F}");
}

#[test]
fn early_errors() {
    for p in ["a**", "a++", "a???", "+", "*a", "(?:", "(?<>a)", "(?<1a>.)", "(?<a", "(?<a>", "[b-a]", "a{2,1}", "\\", "(?a)", "(?<a>.)(?<a>.)"] {
        syntax(p, "");
        syntax(p, "u");
    }
    let f = Flags { unicode: true, unicode_sets: true, ..Flags::default() };
    assert!(matches!(Regex::new(&u16s("a"), f), Err(RegexError::Syntax(_))));
}

#[test]
fn limits() {
    // The budget stops a pattern that needs exponential time.
    let r = re("(a*)*b", "");
    let input = u16s(&"a".repeat(40));
    let mut budget = 100_000;
    assert_eq!(r.exec_at(&input, 0, &mut budget), Err(StepLimit));
    assert_eq!(budget, 0);
    // Deep nesting is a limit of the engine, not a syntax error.
    let deep = format!("{}a{}", "(".repeat(300), ")".repeat(300));
    assert!(matches!(err(&deep, ""), RegexError::Unsupported(_)));
    let ok = format!("{}a{}", "(?:".repeat(200), ")*".repeat(200));
    yes(&ok, "", "aaa");
    // A long input does not use the Rust stack.
    let long = u16s(&"ab".repeat(200_000));
    let mut budget = u64::MAX;
    let caps = re("(?:a|b)*$", "").exec_at(&long, 0, &mut budget).unwrap().unwrap();
    assert_eq!(caps[0], Some((0, 400_000)));
    let caps = re("(.)*c|.*", "").exec_at(&long, 0, &mut budget).unwrap().unwrap();
    assert_eq!(caps[0], Some((0, 400_000)));
}

#[test]
fn common_patterns() {
    assert_eq!(groups("^(\\w+)@(\\w+)\\.com$", "", "joe@example.com"), some(&["joe@example.com", "joe", "example"]));
    assert_eq!(groups("(\\d+)\\.(\\d+)\\.(\\d+)", "", "v1.22.333"), some(&["1.22.333", "1", "22", "333"]));
    assert_eq!(m("^\\s+|\\s+$", "", "  x  ").as_deref(), Some("  "));
    assert_eq!(m("<(\\w+)>.*?</\\1>", "", "<a><b>x</b></a>").as_deref(), Some("<a><b>x</b></a>"));
    assert_eq!(m("[^,]+(?=,|$)", "", "ab,cd").as_deref(), Some("ab"));
    assert_eq!(m("(?:^|\\s)#(\\w+)", "", "a #tag").as_deref(), Some(" #tag"));
    assert_eq!(m("\\bcolou?r\\b", "i", "The COLOR red").as_deref(), Some("COLOR"));
    assert_eq!(m("^(?:25[0-5]|2[0-4]\\d|1?\\d?\\d)(?:\\.(?:25[0-5]|2[0-4]\\d|1?\\d?\\d)){3}$", "", "192.168.1.255").as_deref(), Some("192.168.1.255"));
}
