//! `Intl.Collator` and `localeCompare` with the data of this crate. The order itself is in `collation_cases.rs` and
//! `collation_conformance.rs`.

use gloria_js::Engine;

fn engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_locale_data(Box::new(gloria_locale_data::Cldr));
    engine
}

fn check(cases: &[(&str, &str)]) {
    let mut engine = engine();
    for (script, expected) in cases {
        assert_eq!(engine.eval_script(script).unwrap_or_else(|e| format!("{e:?}")), *expected, "{script}");
    }
}

#[test]
fn chinese_text_has_the_order_of_pinyin() {
    check(&[
        ("['b','a','ä','中','阿'].sort(new Intl.Collator('zh').compare).join('')", "阿中aäb"),
        ("['b','a','ä','中','阿'].sort((a, b) => a.localeCompare(b, 'zh')).join('')", "阿中aäb"),
        // A character has one reading in the data: 长 is `zhǎng`, as in Chrome.
        ("['重庆', '长沙', '北京', '成都', '沈阳'].sort((a, b) => a.localeCompare(b, 'zh-CN')).join()", "北京,成都,重庆,沈阳,长沙"),
        ("['b','a','中','阿'].sort(new Intl.Collator('en').compare).join('')", "ab中阿"),
        ("new Intl.Collator('zh-u-co-pinyin').resolvedOptions().collation", "pinyin"),
        ("new Intl.Collator('zh').resolvedOptions().collation", "default"),
    ]);
}

#[test]
#[cfg(feature = "all-locales")]
fn the_types_and_the_defaults_of_a_locale() {
    check(&[
        ("new Intl.Collator('de-u-co-phonebk').compare('Ärger', 'Af') + ' ' + new Intl.Collator('de').compare('Ärger', 'Af')", "-1 1"),
        ("new Intl.Collator('de', { collation: 'phonebk' }).resolvedOptions().collation", "phonebk"),
        ("new Intl.Collator('da').resolvedOptions().caseFirst", "upper"),
        ("new Intl.Collator('da', { usage: 'search' }).resolvedOptions().caseFirst", "false"),
        ("new Intl.Collator('de-u-co-phonebk', { usage: 'search' }).resolvedOptions().collation", "default"),
        ("new Intl.Collator('th').resolvedOptions().ignorePunctuation", "true"),
        ("new Intl.Collator('th', { ignorePunctuation: false }).compare('a-b', 'ab') === 0", "false"),
        (
            "Intl.supportedValuesOf('collation').join()",
            "compat,dict,emoji,eor,phonebk,phonetic,pinyin,searchjl,stroke,trad,unihan,zhuyin",
        ),
    ]);
}

#[test]
fn locale_compare_keeps_no_result_of_other_arguments() {
    check(&[
        ("'a'.localeCompare('B') + ' ' + 'a'.localeCompare('B', 'en') + ' ' + 'a'.localeCompare('A', 'en', { sensitivity: 'base' }) + ' ' + 'a'.localeCompare('A', 'en')", "-1 -1 0 -1"),
        ("'中'.localeCompare('a', 'en') + ' ' + '中'.localeCompare('a', 'zh') + ' ' + '中'.localeCompare('a', ['en']) + ' ' + '中'.localeCompare('a', 'en')", "1 -1 1 1"),
        // A wrong locale is an error for each call.
        ("let n = 0; for (let i = 0; i < 3; i++) try { 'a'.localeCompare('b', 'x_y'); } catch (e) { n += e instanceof RangeError; } n", "3"),
        // The options of each call are read.
        ("let reads = 0; const o = { get usage() { reads++; } }; for (let i = 0; i < 3; i++) 'a'.localeCompare('b', 'en', o); reads", "3"),
    ]);
    // The data of a new host is used.
    let mut engine = Engine::new();
    assert_eq!(engine.eval_script("'中'.localeCompare('a')").unwrap(), "1");
    struct Chinese;
    impl gloria_js::locale_data::LocaleData for Chinese {
        fn default_locale(&self) -> String {
            "zh".to_string()
        }
        fn available_locales(&self) -> Vec<String> {
            vec!["zh".to_string()]
        }
        fn collation_root(&self) -> Option<&'static gloria_js::locale_data::CollationRoot> {
            gloria_locale_data::Cldr.collation_root()
        }
        fn collation_table(&self, locale: &str, collation: &str) -> Option<&'static gloria_js::locale_data::CollationTable> {
            gloria_locale_data::Cldr.collation_table(locale, collation)
        }
    }
    engine.set_locale_data(Box::new(Chinese));
    assert_eq!(engine.eval_script("'中'.localeCompare('a')").unwrap(), "-1");
}

#[test]
fn a_long_comparison_has_a_step_limit() {
    let mut engine = engine();
    engine.set_step_limit(20_000);
    for unit in ["a", "\\u0301", "\\u0f71", "中", "各", "1", "0", "เ", "-"] {
        for options in ["{}", "{ numeric: true }", "{ ignorePunctuation: true }"] {
            // The two strings are equal on each level, so the comparison reads all of them.
            let script = format!("const s = '{unit}'.repeat(4000000); new Intl.Collator('en', {options}).compare('\\u0332\\u0301\\u0e41x' + s, '\\u0301\\u0332\\u0e41x' + s)");
            let result = engine.eval_script(&format!("{{ {script} }}"));
            assert!(matches!(result, Err(gloria_js::EngineError::StepLimit)), "{unit} {options}: {result:?}");
        }
    }
}

#[test]
fn the_orders_count_for_the_heap_limit() {
    let mut engine = engine();
    engine.set_heap_limit(16 << 20);
    // More different orders than the engine keeps: each object owns its order.
    let script = "
        const all = [], bools = [true, false];
        for (;;) for (const caseFirst of ['upper', 'lower', 'false']) for (const sensitivity of ['base', 'accent', 'case', 'variant'])
            for (const numeric of bools) for (const ignorePunctuation of bools) all.push(new Intl.Collator('en', { caseFirst, sensitivity, numeric, ignorePunctuation }));";
    let start = std::time::Instant::now();
    assert!(matches!(engine.eval_script(script), Err(gloria_js::EngineError::OutOfMemory)));
    assert!(start.elapsed().as_secs() < 60);
}
