//! Line breaking in the inline layout: the break opportunities of the Unicode Line Breaking Algorithm, and the
//! properties of CSS Text that change them (`word-break`, `overflow-wrap`, `line-break`, `white-space`, `hyphens`).
//!
//! The Text interface is `FixedText`. With `font-size: 20px`, a Latin character is 10 pixels wide, and an
//! ideograph or a kana is 20 pixels wide. A combining mark and U+200B have no width.

use gloria::host::{FixedText, NoNetwork, StdClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria::paint::DisplayItem;

fn page(body: &str) -> Page {
    let hosts = Hosts::new(Box::new(FixedText::new()), Box::new(NoNetwork::new()), Box::new(StdClock::new()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let html = format!(
        "<!doctype html><style>body{{margin:0;font-size:20px;line-height:20px}} p{{margin:0}} \
         i{{display:inline-block;width:20px;height:10px}} .m{{width:min-content}}</style>{body}"
    );
    page.load_html(&html, "about:blank");
    page.pump();
    page
}

/// The text of each line: the text items of the display list with one vertical position, from left to right.
/// The white space at the two ends of a line and U+200B are not in the result.
fn lines(body: &str) -> Vec<String> {
    let p = page(body);
    let mut items: Vec<(f32, f32, String)> = p
        .display_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DisplayItem::Text { text, origin, .. } => Some((origin.y, origin.x, text.clone())),
            _ => None,
        })
        .collect();
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out: Vec<(f32, String)> = Vec::new();
    for (y, _, text) in items {
        match out.last_mut() {
            Some(l) if l.0 == y => l.1.push_str(&text),
            _ => out.push((y, text)),
        }
    }
    out.into_iter().map(|l| l.1.replace('\u{200B}', "").trim_ascii().to_string()).collect()
}

/// The width of the element with the id `m`.
fn width(body: &str) -> f32 {
    let mut p = page(body);
    p.eval("document.getElementById('m').getBoundingClientRect().width").unwrap().parse().unwrap()
}

/// True if the element with the id `m` is on the second line.
fn wrapped(body: &str) -> bool {
    let mut p = page(body);
    let top: f32 = p.eval("document.getElementById('m').getBoundingClientRect().top").unwrap().parse().unwrap();
    top >= 20.0
}

#[test]
fn a_line_breaks_at_the_spaces() {
    assert_eq!(lines("<p style='width:100px'>aaa bbb ccc ddd</p>"), ["aaa bbb", "ccc ddd"]);
    assert_eq!(lines("<p style='width:30px'>aaa bbb ccc</p>"), ["aaa", "bbb", "ccc"]);
}

#[test]
fn punctuation_stays_with_its_word() {
    // An opening parenthesis does not end a line, and a closing parenthesis does not start one.
    assert_eq!(lines("<p style='width:60px'>aaaa (bb) cc</p>"), ["aaaa", "(bb)", "cc"]);
    // No break before an exclamation mark, also after a space (rule LB13).
    assert_eq!(lines("<p style='width:50px'>aaaa ! bb</p>"), ["aaaa !", "bb"]);
    // A break is after a hyphen between letters, but not before a number.
    assert_eq!(lines("<p style='width:50px'>well-known</p>"), ["well-", "known"]);
    assert_eq!(lines("<p style='width:50px'>abc 1-2-3</p>"), ["abc", "1-2-3"]);
    // An initial quotation mark stays with the word after it, and a final one with the word before it.
    assert_eq!(lines("<p style='width:60px'>aa \u{201C}bbb\u{201D} cc</p>"), ["aa", "\u{201C}bbb\u{201D}", "cc"]);
    // A dash has a break on its two sides.
    assert_eq!(lines("<p style='width:40px'>aaaa\u{2014}bbbb</p>"), ["aaaa", "\u{2014}", "bbbb"]);
}

#[test]
fn a_url_breaks_after_its_slashes() {
    assert_eq!(lines("<p style='width:100px'>http://example.org/path</p>"), ["http://", "example.org/", "path"]);
}

#[test]
fn numbers_do_not_break() {
    assert_eq!(lines("<p style='width:60px'>aa $1,234.50 bb</p>"), ["aa", "$1,234.50", "bb"]);
    assert_eq!(lines("<p style='width:40px'>aaa 100% b</p>"), ["aaa", "100%", "b"]);
}

#[test]
fn ideographs_break_between_two_characters() {
    assert_eq!(lines("<p style='width:60px'>你好世界你好</p>"), ["你好世", "界你好"]);
    // A full stop and a closing bracket do not start a line; an opening bracket does not end one.
    assert_eq!(lines("<p style='width:40px'>你好。你</p>"), ["你", "好。", "你"]);
    assert_eq!(lines("<p style='width:60px'>你好「世界」</p>"), ["你好", "「世", "界」"]);
    // Latin words in the text stay whole.
    assert_eq!(lines("<p style='width:60px'>你好abc你</p>"), ["你好", "abc你"]);
}

#[test]
fn hangul_breaks_between_syllables() {
    assert_eq!(lines("<p style='width:40px'>한국어 한</p>"), ["한국", "어", "한"]);
}

#[test]
fn a_break_opportunity_follows_the_text_and_not_the_elements() {
    assert_eq!(lines("<p style='width:50px'>aaaa<b>)</b> <em>bb</em></p>"), ["aaaa)", "bb"]);
    assert_eq!(lines("<p style='width:50px'>aa <b>(</b>bbb</p>"), ["aa", "(bbb"]);
    assert_eq!(lines("<p style='width:40px'>你好<b>。</b>你</p>"), ["你", "好。", "你"]);
    // A word in two elements does not break.
    assert_eq!(lines("<p style='width:50px'>aaa b<b>bb</b>b</p>"), ["aaa", "bbbb"]);
    // A regional indicator pair in two elements does not break.
    assert_eq!(lines("<p style='width:20px'><b>\u{1F1E9}</b>\u{1F1EA}</p>").len(), 1);
}

#[test]
fn word_break() {
    assert_eq!(lines("<p style='width:50px;word-break:break-all'>abcdefghij kl</p>"), ["abcde", "fghij", "kl"]);
    // `break-all` does not change the rules of punctuation.
    assert_eq!(lines("<p style='width:30px;word-break:break-all'>ab(cd)</p>"), ["ab", "(c", "d)"]);
    assert_eq!(lines("<p style='width:60px;word-break:keep-all'>你好世界 你好</p>"), ["你好世界", "你好"]);
    assert_eq!(lines("<p style='width:60px;word-break:keep-all'>你好，世界</p>"), ["你好，", "世界"]);
    assert_eq!(lines("<p style='width:60px;word-break:normal'>你好世界 你好</p>"), ["你好世", "界 你", "好"]);
    assert_eq!(lines("<p style='width:50px;word-break:break-word'>abcdefgh ij</p>"), ["abcde", "fgh", "ij"]);
}

#[test]
fn overflow_wrap() {
    assert_eq!(lines("<p style='width:50px'>abcdefgh ij</p>"), ["abcdefgh", "ij"]);
    assert_eq!(lines("<p style='width:50px;overflow-wrap:break-word'>abcdefgh ij</p>"), ["abcde", "fgh", "ij"]);
    assert_eq!(lines("<p style='width:50px;overflow-wrap:anywhere'>abcdefgh ij</p>"), ["abcde", "fgh", "ij"]);
    assert_eq!(lines("<p style='width:50px;word-wrap:break-word'>abcdefgh ij</p>"), ["abcde", "fgh", "ij"]);
    // A word breaks only if the line has no other place to end.
    assert_eq!(lines("<p style='width:50px;overflow-wrap:anywhere'>ab cdefg</p>"), ["ab", "cdefg"]);
    // A combining mark stays with its base.
    assert_eq!(lines("<p style='width:10px;overflow-wrap:anywhere'>e\u{0301}e\u{0301}</p>"), ["e\u{0301}", "e\u{0301}"]);
}

#[test]
fn min_content_width() {
    assert_eq!(width("<div id=m class=m>abcdef gh</div>"), 60.0);
    assert_eq!(width("<div id=m class=m>well-known</div>"), 50.0);
    assert_eq!(width("<div id=m class=m>你好。</div>"), 40.0);
    assert_eq!(width("<div id=m class=m>a\u{00A0}b c</div>"), 30.0);
    // `overflow-wrap: break-word` does not change the min-content width; `anywhere` does.
    assert_eq!(width("<div id=m class=m style='overflow-wrap:break-word'>abcdef gh</div>"), 60.0);
    assert_eq!(width("<div id=m class=m style='overflow-wrap:anywhere'>abcdef gh</div>"), 10.0);
    assert_eq!(width("<div id=m class=m style='word-break:break-word'>abcdef gh</div>"), 10.0);
    assert_eq!(width("<div id=m class=m style='word-break:break-all'>abcdef gh</div>"), 10.0);
    assert_eq!(width("<div id=m class=m style='word-break:keep-all'>你好 你</div>"), 40.0);
    assert_eq!(width("<div id=m class=m style='line-break:anywhere'>ab(c)</div>"), 10.0);
    assert_eq!(width("<div id=m class=m style='white-space:nowrap'>ab cd</div>"), 50.0);
    // The hyphen of a soft hyphen is a part of the line.
    assert_eq!(width("<div id=m class=m>abcd\u{00AD}ef</div>"), 50.0);
    assert_eq!(width("<div id=m class=m style='hyphens:none'>abcd\u{00AD}ef</div>"), 60.0);
    // The max-content width has no hyphen.
    assert_eq!(width("<div id=m style='width:max-content'>abcd\u{00AD}ef</div>"), 60.0);
}

#[test]
fn line_break_strictness() {
    let kana = "きゃく";
    assert_eq!(lines(&format!("<p style='width:20px'>{kana}</p>")), ["き", "ゃ", "く"]);
    assert_eq!(lines(&format!("<p style='width:20px;line-break:normal'>{kana}</p>")), ["き", "ゃ", "く"]);
    assert_eq!(lines(&format!("<p style='width:20px;line-break:loose'>{kana}</p>")), ["き", "ゃ", "く"]);
    assert_eq!(lines(&format!("<p style='width:20px;line-break:strict'>{kana}</p>")), ["きゃ", "く"]);
    // An iteration mark.
    assert_eq!(lines("<p style='width:20px'>人々人</p>"), ["人々", "人"]);
    assert_eq!(lines("<p style='width:20px;line-break:loose'>人々人</p>"), ["人", "々", "人"]);
    // A wave dash breaks from the character before it in Chinese and Japanese text only, and not with `strict`.
    assert_eq!(lines("<p style='width:20px'>あ〜い</p>"), ["あ〜", "い"]);
    assert_eq!(lines("<p lang=ja style='width:20px'>あ〜い</p>"), ["あ", "〜", "い"]);
    assert_eq!(lines("<div lang=zh-Hant><p style='width:20px'>あ<b>〜</b>い</p></div>"), ["あ", "〜", "い"]);
    assert_eq!(lines("<div lang=ja><p lang=en style='width:20px'>あ〜い</p></div>"), ["あ〜", "い"]);
    assert_eq!(lines("<p lang=ja style='width:20px;line-break:strict'>あ〜い</p>"), ["あ〜", "い"]);
    // A full width question mark breaks from the character before it with `loose` in Japanese text.
    assert_eq!(lines("<p lang=ja style='width:20px'>何？</p>"), ["何？"]);
    assert_eq!(lines("<p lang=ja style='width:20px;line-break:loose'>何？</p>"), ["何", "？"]);
    assert_eq!(lines("<p style='width:20px;line-break:loose'>何？</p>"), ["何？"]);
}

#[test]
fn line_break_anywhere() {
    assert_eq!(lines("<p style='width:30px;line-break:anywhere'>ab(cd)</p>"), ["ab(", "cd)"]);
    assert_eq!(lines("<p style='width:30px;line-break:anywhere'>a\u{00A0}b\u{2060}cd</p>").len(), 2);
    assert_eq!(lines("<p style='width:10px;line-break:anywhere'>e\u{0301}e\u{0301}</p>"), ["e\u{0301}", "e\u{0301}"]);
}

#[test]
fn white_space() {
    assert_eq!(lines("<p style='width:50px;white-space:nowrap'>aaa bbb ccc</p>"), ["aaa bbb ccc"]);
    assert_eq!(lines("<p style='width:50px;white-space:pre'>aaa  bbb\nccc ddd</p>"), ["aaa  bbb", "ccc ddd"]);
    assert_eq!(lines("<p style='width:50px;white-space:pre-wrap'>aa  bb\ncc dd</p>"), ["aa", "bb", "cc dd"]);
    assert_eq!(lines("<p style='width:50px;white-space:pre-line'>aa   bb\ncc dd ee</p>"), ["aa bb", "cc dd", "ee"]);
    assert_eq!(lines("<p style='width:50px;white-space:normal'>aa   bb\ncc dd</p>"), ["aa bb", "cc dd"]);
    // No break in an element that does not wrap, and a break around it.
    assert_eq!(lines("<p style='width:50px'>aa <span style='white-space:nowrap'>bb cc</span> dd</p>"), ["aa", "bb cc", "dd"]);
    // Ideographs do not break in text that does not wrap.
    assert_eq!(lines("<p style='width:40px;white-space:nowrap'>你好世界</p>"), ["你好世界"]);
}

#[test]
fn a_separator_character_forces_a_line_break() {
    assert_eq!(lines("<p style='width:200px'>aa\u{2028}bb</p>"), ["aa", "bb"]);
}

#[test]
fn soft_hyphen() {
    // The soft hyphen does not show in a line that does not end at it.
    assert_eq!(lines("<p style='width:100px'>abcd\u{00AD}efgh</p>"), ["abcdefgh"]);
    assert_eq!(lines("<p style='width:60px'>abcd\u{00AD}efgh</p>"), ["abcd-", "efgh"]);
    assert_eq!(lines("<p style='width:60px;hyphens:manual'>abcd\u{00AD}efgh</p>"), ["abcd-", "efgh"]);
    assert_eq!(lines("<p style='width:60px;hyphens:auto'>abcd\u{00AD}efgh</p>"), ["abcd-", "efgh"]);
    assert_eq!(lines("<p style='width:60px;hyphens:none'>abcd\u{00AD}efgh</p>"), ["abcdefgh"]);
    // The hyphen must fit: the line ends at the space before the word.
    assert_eq!(lines("<p style='width:70px'>ab cdef\u{00AD}gh</p>"), ["ab", "cdefgh"]);
    // The word has three parts.
    assert_eq!(lines("<p style='width:30px'>ab\u{00AD}cd\u{00AD}ef</p>"), ["ab-", "cd-", "ef"]);
    // The soft hyphen and the text after it are in different elements.
    assert_eq!(lines("<p style='width:60px'>abcd\u{00AD}<b>efgh</b></p>"), ["abcd-", "efgh"]);
    // A space after the soft hyphen: the line ends at the space, without a hyphen.
    assert_eq!(lines("<p style='width:40px'>abcd\u{00AD} ef</p>"), ["abcd", "ef"]);
}

#[test]
fn hyphens_auto_is_not_supported() {
    let mut p = page("<p id=m style='hyphens:none'></p>");
    let query = "[CSS.supports('hyphens','auto'), CSS.supports('hyphens','manual'), CSS.supports('hyphens','none'), \
                 CSS.supports('word-break','keep-all'), CSS.supports('line-break','strict'), CSS.supports('overflow-wrap','break-word'), \
                 getComputedStyle(document.getElementById('m')).hyphens, getComputedStyle(document.body).lineBreak, \
                 getComputedStyle(document.body).wordBreak, getComputedStyle(document.body).overflowWrap]";
    assert_eq!(p.eval(query).unwrap(), "false,true,true,true,true,true,none,auto,normal,normal");
}

#[test]
fn no_break_space_word_joiner_and_zero_width_space() {
    assert_eq!(lines("<p style='width:50px'>aaa&nbsp;bbb cc</p>"), ["aaa\u{00A0}bbb", "cc"]);
    assert_eq!(lines("<p style='width:40px'>你&#x2060;好你</p>"), ["你\u{2060}好", "你"]);
    assert_eq!(lines("<p style='width:50px'>aaaa&#x200B;bbbb</p>"), ["aaaa", "bbbb"]);
    assert_eq!(lines("<p style='width:100px'>aaaa&#x200B;bbbb</p>"), ["aaaabbbb"]);
}

#[test]
fn wbr() {
    assert_eq!(lines("<p style='width:50px'>aaaa<wbr>bbbb</p>"), ["aaaa", "bbbb"]);
    assert_eq!(lines("<p style='width:100px'>aaaa<wbr>bbbb</p>"), ["aaaabbbb"]);
    // No break in text that does not wrap.
    assert_eq!(lines("<p style='width:50px;white-space:nowrap'>aaaa<wbr>bbbb</p>"), ["aaaabbbb"]);
}

#[test]
fn an_atomic_inline_has_a_break_on_its_two_sides() {
    // The inline-block is 20 pixels wide.
    assert!(wrapped("<p style='width:50px'>aaaa<i id=m></i></p>"));
    assert!(wrapped("<p style='width:50px'>aaa)<i id=m></i></p>"));
    assert_eq!(lines("<p style='width:50px'>aaa<i></i>)bb</p>"), ["aaa", ")bb"]);
    // For Web compatibility, also at a no-break space. A word joiner joins.
    assert!(wrapped("<p style='width:50px'>aaaa&nbsp;<i id=m></i></p>"));
    assert!(!wrapped("<p style='width:50px'>aaaa&#x2060;<i id=m></i></p>"));
    // The text after the word joiner does not fit after the inline-block: the two go to the second line.
    assert!(!wrapped("<p style='width:50px'>aaa<i id=m></i>bbb</p>"));
    assert!(wrapped("<p style='width:50px'>aaa<i id=m></i>&#x2060;bbb</p>"));
}
