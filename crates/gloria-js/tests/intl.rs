//! `Intl` without a host: the only locale is `en`, with the root data of each service.

use gloria_js::locale_data::{ListKind, ListPatterns, LocaleData, Width};
use gloria_js::Engine;

fn eval(engine: &mut Engine, source: &str) -> String {
    engine.eval_script(source).unwrap_or_else(|e| format!("error: {e}"))
}

#[test]
fn without_a_host_the_only_locale_is_en() {
    let mut e = Engine::new();
    assert_eq!(eval(&mut e, "Intl.NumberFormat.supportedLocalesOf(['de', 'en-GB', 'zh']).join()"), "en-GB");
    assert_eq!(eval(&mut e, "new Intl.NumberFormat('de').resolvedOptions().locale"), "en");
    assert_eq!(eval(&mut e, "new Intl.Locale('zh-hant-tw').toString()"), "zh-Hant-TW");
    assert_eq!(eval(&mut e, "Intl.getCanonicalLocales('EN-us')[0]"), "en-US");
}

#[test]
fn without_a_host_the_services_use_the_root_data() {
    let mut e = Engine::new();
    assert_eq!(eval(&mut e, "new Intl.NumberFormat().format(1234567.891)"), "1,234,567.891");
    assert_eq!(eval(&mut e, "(0.25).toLocaleString('en', { style: 'percent' })"), "25%");
    assert_eq!(eval(&mut e, "new Intl.PluralRules().select(1) + ' ' + new Intl.PluralRules().select(2)"), "one other");
    assert_eq!(eval(&mut e, "new Intl.ListFormat().format(['a', 'b', 'c'])"), "a, b, c");
    assert_eq!(eval(&mut e, "new Intl.RelativeTimeFormat().format(-2, 'day')"), "2 days ago");
    assert_eq!(eval(&mut e, "new Intl.Collator().compare('a', 'B')"), "-1");
    assert_eq!(eval(&mut e, "[...new Intl.Segmenter().segment('e\\u0301a')].length"), "2");
    assert_eq!(eval(&mut e, "String(new Intl.DisplayNames('en', { type: 'region', fallback: 'none' }).of('US'))"), "undefined");
}

/// A host with one locale and one record. All other records are the root data.
struct OneLocale;

impl LocaleData for OneLocale {
    fn available_locales(&self) -> Vec<String> {
        vec!["zh".to_string()]
    }

    fn default_locale(&self) -> String {
        "zh".to_string()
    }

    fn list_patterns(&self, locale: &str, _kind: ListKind, _width: Width) -> Option<ListPatterns> {
        let pattern = || "{0}、{1}".to_string();
        (locale == "zh").then(|| ListPatterns { start: pattern(), middle: pattern(), end: "{0}和{1}".to_string(), pair: "{0}和{1}".to_string() })
    }
}

#[test]
fn a_host_gives_the_locales_and_the_records() {
    let mut e = Engine::new();
    e.set_locale_data(Box::new(OneLocale));
    assert_eq!(eval(&mut e, "new Intl.ListFormat().resolvedOptions().locale"), "zh");
    assert_eq!(eval(&mut e, "new Intl.ListFormat('zh').format(['a', 'b', 'c'])"), "a、b和c");
    // The host has no number data: the engine uses the root data, not the data of a different locale.
    assert_eq!(eval(&mut e, "new Intl.NumberFormat('zh').format(1234.5)"), "1,234.5");
    assert_eq!(eval(&mut e, "Intl.ListFormat.supportedLocalesOf(['en', 'zh-CN']).join()"), "zh-CN");
}

#[test]
fn without_a_host_date_time_format_uses_the_root_data() {
    let mut e = Engine::new();
    let d = "new Date(Date.UTC(2024, 1, 29, 15, 4, 5))";
    assert_eq!(eval(&mut e, &format!("new Intl.DateTimeFormat('en', {{ timeZone: 'UTC' }}).format({d})")), "2024-02-29");
    assert_eq!(eval(&mut e, &format!("new Intl.DateTimeFormat('en', {{ timeZone: 'UTC', dateStyle: 'full', timeStyle: 'long' }}).format({d})")), "2024 M02 29, Thu 15:04:05 GMT");
    assert_eq!(eval(&mut e, &format!("{d}.toLocaleTimeString('en', {{ timeZone: 'UTC', hour12: true }})")), "3:04:05 PM");
    assert_eq!(eval(&mut e, "new Temporal.PlainDate(2024, 2, 29, 'hebrew').toLocaleString('en', { calendar: 'hebrew' })"), "am 5784-M05L-20");
}

/// A string value has the white space of StringToNumber: U+0085 is White_Space in Unicode, but not in JS.
#[test]
fn number_format_reads_the_white_space_of_js() {
    let mut e = Engine::new();
    assert_eq!(eval(&mut e, r"new Intl.NumberFormat().format(' ﻿ 12 　')"), "12");
    assert_eq!(eval(&mut e, r"new Intl.NumberFormat().format('\u0085 12')"), "NaN");
}
