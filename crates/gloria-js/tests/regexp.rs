//! End-to-end tests of the RegExp built-in and of regular expression literals.

use gloria_js::{Engine, EngineError};

fn eval(src: &str) -> String {
    Engine::new().eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

#[test]
fn literal_and_exec_result() {
    assert_eq!(eval(r"var m = /(\d+)-(?<w>[a-z]+)/.exec('x 12-ab y'); [m[0], m[1], m.groups.w, m.index, m.input].join('|')"), "12-ab|12|ab|2|x 12-ab y");
    assert_eq!(eval(r"var m = /(a)|(b)/d.exec('b'); JSON.stringify(m.indices)"), "[[0,1],null,[0,1]]");
    assert_eq!(eval("/a/.exec('b')"), "null");
    assert_eq!(eval("typeof /a/ + ' ' + Object.prototype.toString.call(/a/)"), "object [object RegExp]");
    // Each evaluation of a literal makes a new object.
    assert_eq!(eval("function f() { return /a/g } f() === f()"), "false");
}

#[test]
fn last_index_and_flags() {
    assert_eq!(eval("var r = /a/g; r.test('aa'); r.test('aa'); r.lastIndex + ',' + r.test('aa') + ',' + r.lastIndex"), "2,false,0");
    assert_eq!(eval("var r = /a/y; r.lastIndex = 1; r.test('ba') + ',' + r.lastIndex"), "true,2");
    assert_eq!(eval("JSON.stringify(Object.getOwnPropertyDescriptor(/a/, 'lastIndex'))"), r#"{"value":0,"writable":true,"enumerable":false,"configurable":false}"#);
    assert_eq!(eval("/a/ysmigd.flags + ' ' + new RegExp('a/b', 'v').source + ' ' + String(new RegExp(''))"), r"dgimsy a\/b /(?:)/");
    assert_eq!(eval("new RegExp(/x/gi).flags + new RegExp(/x/gi, 'm').flags"), "gim");
    assert_eq!(eval("var r = /a/; RegExp(r) === r"), "true");
}

#[test]
fn constructor_errors() {
    assert_eq!(eval("try { new RegExp('(') } catch (e) { e instanceof SyntaxError }"), "true");
    assert_eq!(eval("try { new RegExp('a', 'gg') } catch (e) { e instanceof SyntaxError }"), "true");
    assert_eq!(eval("try { /a/.exec.call({}, 'a') } catch (e) { e instanceof TypeError }"), "true");
}

#[test]
fn invalid_literal_is_an_early_error() {
    for src in ["var x; /(/", "if (false) { /a**/ }", "/a/gg", r"/\p{Nope}/u"] {
        let r = Engine::new().eval_script(src);
        assert!(matches!(&r, Err(EngineError::Parse { name, .. }) if name == "SyntaxError"), "{src}: {r:?}");
    }
}

#[test]
fn string_methods_use_the_symbols() {
    assert_eq!(eval(r"'a1b22c'.match(/\d+/g).join()"), "1,22");
    assert_eq!(eval(r"'a1b22c'.match(/\d+/).index"), "1");
    assert_eq!(eval(r"[...'a1b22'.matchAll(/\d(\d)?/g)].map(m => m[0] + ':' + m[1]).join()"), "1:undefined,22:2");
    assert_eq!(eval(r"'john smith'.replace(/(?<f>\w+)\s(?<l>\w+)/, '$<l>, $<f> [$1|$2|$&|$`|$\'|$$|$3]')"), "smith, john [john|smith|john smith|||$|$3]");
    assert_eq!(eval(r"'abc'.replace(/b/g, (m, i, s) => m.toUpperCase() + i + s)"), "aB1abcc");
    assert_eq!(eval("'aXbXc'.replaceAll(/x/gi, '-')"), "a-b-c");
    assert_eq!(eval("'abc'.search(/c/) + ',' + 'abc'.search(/d/)"), "2,-1");
    assert_eq!(eval(r"'a1b2c'.split(/\d/).join() + '|' + 'a1b'.split(/(\d)/).join() + '|' + 'abc'.split(/(?:)/u, 2).join()"), "a,b,c|a,1,b|a,b");
    assert_eq!(eval("'abc'.split({ [Symbol.split](s, l) { return s + '!' + l } }, 3)"), "abc!3");
    assert_eq!(eval("try { 'abc'.startsWith(/a/) } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("try { 'abc'.replaceAll(/a/, '') } catch (e) { e instanceof TypeError }"), "true");
    // A plain string pattern: the characters of a regular expression have no special meaning.
    assert_eq!(eval("'a.b'.replace('.', '$&$&') + 'a.b'.split('.').length"), "a..b2");
}

#[test]
fn exec_override_and_species() {
    assert_eq!(eval("var r = /a/; r.exec = function () { return null }; r.test('a')"), "false");
    assert_eq!(eval("var r = /a/; r.exec = function () { return 1 }; try { r.test('a') } catch (e) { e instanceof TypeError }"), "true");
    assert_eq!(eval("class R extends RegExp {} var m = 'a-b'.split(new R('-')); new R('a') instanceof R && m.length === 2 && RegExp[Symbol.species] === RegExp"), "true");
}

#[test]
fn escape_and_legacy_statics() {
    assert_eq!(eval("RegExp.escape('a.b c')"), r"\x61\.b\x20c");
    assert_eq!(eval("/(b)(c)/.exec('abcd'); [RegExp.$1, RegExp.$2, RegExp.lastMatch, RegExp.leftContext, RegExp.rightContext, RegExp.lastParen, RegExp.input].join()"), "b,c,bc,a,d,c,abcd");
    assert_eq!(eval("var r = /a/g; r.compile('b', 'i'); r.flags + r.source + r.lastIndex"), "ib0");
}

#[test]
fn unicode_matching() {
    assert_eq!(eval(r"/^\p{Lu}.$/u.test('A\u{1F600}') + ',' + /^.$/.test('\u{1F600}') + ',' + /\u{1F600}/v.exec('x\u{1F600}').index"), "true,false,1");
    assert_eq!(eval("'\\u{1F600}'.split(/(?:)/u).length + ',' + '\\u{1F600}'.split(/(?:)/).length"), "1,2");
}

#[test]
fn step_limit_stops_the_matcher() {
    let mut e = Engine::new();
    e.set_step_limit(200_000);
    let r = e.eval_script("/^(a+)+$/.test('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!')");
    assert!(matches!(r, Err(EngineError::StepLimit)), "{r:?}");
}

/// The case mappings are the ones of Unicode 17.0.0 with each compiler. Unicode 18 maps U+A7DD to U+0277.
#[test]
fn case_mappings_have_the_unicode_version_of_the_engine() {
    assert_eq!(eval(r"'꟝'.toLowerCase() === '꟝' && 'ɷ'.toUpperCase() === 'ɷ'"), "true");
    assert_eq!(eval(r"/꟝/i.test('ɷ') || /꟝/iu.test('ɷ')"), "false");
    assert_eq!(eval(r"'ΑΣ Σ'.toLowerCase() + 'ß'.toUpperCase() + 'İ'.toLowerCase().length"), "ας σSS2");
}
