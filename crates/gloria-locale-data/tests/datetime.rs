//! `Intl.DateTimeFormat` with the CLDR data. The time zone is UTC: these tests have no time zone data.

use gloria_js::Engine;

fn eval(source: &str) -> String {
    let mut engine = Engine::new();
    engine.set_locale_data(Box::new(gloria_locale_data::Cldr));
    engine.eval_script(source).unwrap_or_else(|e| format!("error: {e}"))
}

const D: &str = "const d = new Date(Date.UTC(2024, 1, 29, 15, 4, 5, 678)); const e = new Date(Date.UTC(2024, 2, 3, 9, 0, 0));";

fn format(locale: &str, options: &str) -> String {
    eval(&format!("{D} new Intl.DateTimeFormat('{locale}', {{ timeZone: 'UTC', {options} }}).format(d)"))
}

fn range(locale: &str, options: &str) -> String {
    eval(&format!("{D} new Intl.DateTimeFormat('{locale}', {{ timeZone: 'UTC', {options} }}).formatRange(d, e)"))
}

#[test]
fn styles() {
    assert_eq!(format("en", "dateStyle: 'full'"), "Thursday, February 29, 2024");
    assert_eq!(format("en", "dateStyle: 'medium', timeStyle: 'short'"), "Feb 29, 2024, 3:04 PM");
    assert_eq!(format("en", "timeStyle: 'full'"), "3:04:05 PM Coordinated Universal Time");
    assert_eq!(format("en-GB", "dateStyle: 'short', timeStyle: 'medium'"), "29/02/2024, 15:04:05");
    assert_eq!(format("zh", "dateStyle: 'full'"), "2024年2月29日星期四");
    assert_eq!(format("zh", "dateStyle: 'long', timeStyle: 'short'"), "2024年2月29日 15:04");
    assert_eq!(format("de", "dateStyle: 'long'"), "29. Februar 2024");
    assert_eq!(format("ja", "dateStyle: 'long', calendar: 'japanese'"), "令和6年2月29日");
}

#[test]
fn components() {
    assert_eq!(format("en", ""), "2/29/2024");
    assert_eq!(format("en", "year: 'numeric', month: 'long'"), "February 2024");
    assert_eq!(format("en", "weekday: 'short', hour: 'numeric'"), "Thu 3 PM");
    assert_eq!(format("en", "hour: '2-digit', minute: '2-digit', hour12: false"), "15:04");
    assert_eq!(format("en", "minute: 'numeric', second: 'numeric', fractionalSecondDigits: 2"), "04:05.67");
    assert_eq!(format("en", "hour: 'numeric', dayPeriod: 'long'"), "3 in the afternoon");
    assert_eq!(format("en", "year: 'numeric', era: 'short'"), "2024 AD");
    assert_eq!(format("en", "hour: 'numeric', timeZoneName: 'longOffset'"), "3 PM GMT");
    assert_eq!(format("zh", "month: 'short', day: 'numeric', hour: 'numeric', minute: 'numeric'"), "2月29日 15:04");
    assert_eq!(format("zh", "year: 'numeric', month: 'long', calendar: 'chinese'"), "2024甲辰年正月");
    assert_eq!(format("en", "dateStyle: 'medium', calendar: 'hebrew'"), "20 Adar I 5784");
    assert_eq!(format("ar", "dateStyle: 'medium', numberingSystem: 'arab'"), "٢٩‏/٠٢‏/٢٠٢٤");
}

#[test]
fn ranges() {
    assert_eq!(range("en", "dateStyle: 'medium'"), "Feb 29\u{2009}\u{2013}\u{2009}Mar 3, 2024");
    assert_eq!(range("en", "year: 'numeric', month: 'long'"), "February\u{2009}\u{2013}\u{2009}March 2024");
    // The pattern of zh has a numeric month. The interval pattern comes from the fields of the pattern, as in V8.
    assert_eq!(range("zh", "dateStyle: 'long'"), "2024/2/29 \u{2013} 2024/3/3");
    assert_eq!(eval(&format!("{D} new Intl.DateTimeFormat('en', {{ timeZone: 'UTC', hour: 'numeric', minute: 'numeric' }}).formatRange(d, new Date(+d + 3600000))")), "3:04\u{2009}\u{2013}\u{2009}4:04 PM");
}

#[test]
fn temporal_values() {
    assert_eq!(eval("new Temporal.PlainDate(2024, 2, 29).toLocaleString('en', { dateStyle: 'long' })"), "February 29, 2024");
    assert_eq!(eval("new Temporal.PlainTime(15, 4, 5).toLocaleString('zh')"), "15:04:05");
    assert_eq!(eval("new Temporal.PlainYearMonth(2024, 2, 'gregory').toLocaleString('en', { calendar: 'gregory' })"), "2/2024");
    assert_eq!(eval("Temporal.ZonedDateTime.from('2024-02-29T15:04:05+00:00[UTC]').toLocaleString('en')"), "2/29/2024, 3:04:05 PM UTC");
}
