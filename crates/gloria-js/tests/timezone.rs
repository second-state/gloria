//! Named time zones with the time zone data of a host. The host of these tests has one time zone with two
//! transitions. Thus the tests do not depend on the files of the operating system.

use gloria_js::{Clock, Engine, EngineError, TimeZoneData, TimeZoneName};

/// 2020-03-29T01:00Z: the offset changes from +01:00 to +02:00.
const SPRING: i64 = 1_585_443_600;
/// 2020-10-25T01:00Z: the offset changes from +02:00 to +01:00.
const AUTUMN: i64 = 1_603_587_600;
/// A change of the rules that keeps the offset. It is not a transition for JavaScript.
const SAME_OFFSET: i64 = 1_500_000_000;

struct OneZone;

impl TimeZoneData for OneZone {
    fn identifiers(&self) -> Vec<TimeZoneName> {
        let name = |name: &str, primary: &str| TimeZoneName { name: name.into(), primary: primary.into() };
        vec![name("Test/Dst", "Test/Dst"), name("Test/Link", "Test/Dst"), name("Etc/UTC", "Etc/UTC"), name("Test/Other", "Test/Other")]
    }
    fn offset(&self, id: &str, t: i64) -> Option<i32> {
        match id {
            "Test/Dst" | "Test/Link" => Some(if (SPRING..AUTUMN).contains(&t) { 7200 } else { 3600 }),
            "Etc/UTC" => Some(0),
            "Test/Other" => Some(3600),
            _ => None,
        }
    }
    fn next_transition(&self, id: &str, t: i64) -> Option<i64> {
        if !id.starts_with("Test/") || id == "Test/Other" {
            return None;
        }
        [SAME_OFFSET, SPRING, AUTUMN].into_iter().find(|x| *x > t)
    }
    fn previous_transition(&self, id: &str, t: i64) -> Option<i64> {
        if !id.starts_with("Test/") || id == "Test/Other" {
            return None;
        }
        [AUTUMN, SPRING, SAME_OFFSET].into_iter().find(|x| *x < t)
    }
}

struct ZoneClock;

impl Clock for ZoneClock {
    fn now(&self) -> i128 {
        // 2020-06-01T10:00Z.
        1_591_005_600_000_000_000
    }
    fn time_zone(&self) -> String {
        "Test/Dst".into()
    }
}

fn engine() -> Engine {
    let mut e = Engine::new();
    e.set_time_zone_data(Box::new(OneZone));
    e
}

fn eval(source: &str) -> String {
    engine().eval_script(source).unwrap_or_else(|e| format!("error: {e}"))
}

#[test]
fn a_named_time_zone_without_data_is_not_implemented() {
    let mut e = Engine::new();
    let r = e.eval_script("new Temporal.ZonedDateTime(0n, 'Test/Dst')");
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
    assert_eq!(e.eval_script("new Temporal.ZonedDateTime(0n, 'UTC').toString()").unwrap(), "1970-01-01T00:00:00+00:00[UTC]");
    assert_eq!(e.eval_script("new Temporal.ZonedDateTime(0n, '+01:00').toString()").unwrap(), "1970-01-01T01:00:00+01:00[+01:00]");
}

#[test]
fn an_unknown_name_is_a_range_error() {
    let r = engine().eval_script("new Temporal.ZonedDateTime(0n, 'Mars/Olympus_Mons')");
    assert!(matches!(&r, Err(EngineError::Thrown { name: Some(n), .. }) if n == "RangeError"), "{r:?}");
}

#[test]
fn the_name_gets_the_case_of_the_host() {
    assert_eq!(eval("new Temporal.ZonedDateTime(0n, 'tEsT/dST').timeZoneId"), "Test/Dst");
    assert_eq!(eval("new Temporal.ZonedDateTime(0n, 'test/link').timeZoneId"), "Test/Link");
    assert_eq!(eval("new Temporal.ZonedDateTime(0n, 'etc/utc').timeZoneId"), "Etc/UTC");
}

#[test]
fn two_names_of_one_time_zone_are_equal() {
    let script = "const a = new Temporal.ZonedDateTime(0n, 'Test/Dst'), b = a.withTimeZone('Test/Link'), c = a.withTimeZone('Test/Other');
        [a.equals(b), a.equals(c), a.withTimeZone('UTC').equals(a.withTimeZone('Etc/UTC')), a.until(b, { largestUnit: 'days' }).toString()].join()";
    assert_eq!(eval(script), "true,false,true,PT0S");
}

#[test]
fn offsets_and_text() {
    assert_eq!(eval("Temporal.Instant.from('2020-01-01T00:00Z').toZonedDateTimeISO('Test/Dst').toString()"), "2020-01-01T01:00:00+01:00[Test/Dst]");
    assert_eq!(eval("Temporal.Instant.from('2020-07-01T00:00Z').toZonedDateTimeISO('Test/Dst').toString()"), "2020-07-01T02:00:00+02:00[Test/Dst]");
    assert_eq!(eval("Temporal.Instant.from('2020-07-01T00:00Z').toString({ timeZone: 'Test/Dst' })"), "2020-07-01T02:00:00+02:00");
    assert_eq!(eval("Temporal.ZonedDateTime.from('2020-07-01T02:00[Test/Dst]').offsetNanoseconds"), "7200000000000");
}

#[test]
fn a_time_in_a_gap() {
    let from = |d: &str| eval(&format!("Temporal.ZonedDateTime.from('2020-03-29T02:30[Test/Dst]', {{ disambiguation: '{d}' }}).toString()"));
    assert_eq!(from("compatible"), "2020-03-29T03:30:00+02:00[Test/Dst]");
    assert_eq!(from("later"), "2020-03-29T03:30:00+02:00[Test/Dst]");
    assert_eq!(from("earlier"), "2020-03-29T01:30:00+01:00[Test/Dst]");
    assert!(from("reject").starts_with("error: uncaught RangeError"));
}

#[test]
fn a_time_in_an_overlap() {
    let from = |d: &str| eval(&format!("Temporal.PlainDateTime.from('2020-10-25T02:30').toZonedDateTime('Test/Dst', {{ disambiguation: '{d}' }}).toString()"));
    assert_eq!(from("compatible"), "2020-10-25T02:30:00+02:00[Test/Dst]");
    assert_eq!(from("earlier"), "2020-10-25T02:30:00+02:00[Test/Dst]");
    assert_eq!(from("later"), "2020-10-25T02:30:00+01:00[Test/Dst]");
    assert!(from("reject").starts_with("error: uncaught RangeError"));
}

#[test]
fn the_offset_option() {
    let from = |text: &str, o: &str| eval(&format!("Temporal.ZonedDateTime.from('{text}', {{ offset: '{o}' }}).toString()"));
    // The offset of the text selects one of the two instants of an overlap.
    assert_eq!(from("2020-10-25T02:30+01:00[Test/Dst]", "reject"), "2020-10-25T02:30:00+01:00[Test/Dst]");
    assert!(from("2020-07-01T12:00+01:00[Test/Dst]", "reject").starts_with("error: uncaught RangeError"));
    assert_eq!(from("2020-07-01T12:00+01:00[Test/Dst]", "use"), "2020-07-01T13:00:00+02:00[Test/Dst]");
    assert_eq!(from("2020-07-01T12:00+01:00[Test/Dst]", "ignore"), "2020-07-01T12:00:00+02:00[Test/Dst]");
    assert_eq!(from("2020-07-01T12:00+01:00[Test/Dst]", "prefer"), "2020-07-01T12:00:00+02:00[Test/Dst]");
}

#[test]
fn the_length_of_a_day() {
    let hours = |date: &str| eval(&format!("Temporal.ZonedDateTime.from('{date}T12:00[Test/Dst]').hoursInDay"));
    assert_eq!(hours("2020-03-29"), "23");
    assert_eq!(hours("2020-10-25"), "25");
    assert_eq!(hours("2020-06-01"), "24");
    assert_eq!(eval("Temporal.ZonedDateTime.from('2020-03-29T12:00[Test/Dst]').startOfDay().toString()"), "2020-03-29T00:00:00+01:00[Test/Dst]");
    // One day is 23 hours, thus 12 hours are more than half of it.
    assert_eq!(eval("Temporal.ZonedDateTime.from('2020-03-29T12:30[Test/Dst]').round('day').toString()"), "2020-03-30T00:00:00+02:00[Test/Dst]");
}

#[test]
fn arithmetic_uses_the_wall_clock_for_days() {
    assert_eq!(eval("Temporal.ZonedDateTime.from('2020-03-28T12:00[Test/Dst]').add({ days: 1 }).toString()"), "2020-03-29T12:00:00+02:00[Test/Dst]");
    assert_eq!(eval("Temporal.ZonedDateTime.from('2020-03-28T12:00[Test/Dst]').add({ hours: 24 }).toString()"), "2020-03-29T13:00:00+02:00[Test/Dst]");
    let script = "const a = Temporal.ZonedDateTime.from('2020-03-28T12:00[Test/Dst]'), b = Temporal.ZonedDateTime.from('2020-03-29T12:00[Test/Dst]');
        [a.until(b).toString(), a.until(b, { largestUnit: 'days' }).toString(), Temporal.Duration.from({ days: 1 }).total({ unit: 'hours', relativeTo: a })].join()";
    assert_eq!(eval(script), "PT23H,P1D,23");
}

#[test]
fn transitions() {
    let t = |from: &str, direction: &str| eval(&format!("String(Temporal.ZonedDateTime.from('{from}[Test/Dst]').getTimeZoneTransition('{direction}'))"));
    assert_eq!(t("2020-01-01T00:00", "next"), "2020-03-29T03:00:00+02:00[Test/Dst]");
    assert_eq!(t("2020-06-01T00:00", "next"), "2020-10-25T02:00:00+01:00[Test/Dst]");
    assert_eq!(t("2020-06-01T00:00", "previous"), "2020-03-29T03:00:00+02:00[Test/Dst]");
    assert_eq!(t("2021-01-01T00:00", "next"), "null");
    // The change of the rules in 2017 keeps the offset.
    assert_eq!(t("2020-01-01T00:00", "previous"), "null");
    assert_eq!(t("2010-01-01T00:00", "next"), "2020-03-29T03:00:00+02:00[Test/Dst]");
    assert_eq!(eval("String(new Temporal.ZonedDateTime(0n, 'Test/Other').getTimeZoneTransition('next'))"), "null");
}

#[test]
fn date_uses_the_system_time_zone() {
    let mut e = engine();
    e.set_clock(Box::new(ZoneClock));
    let mut eval = |source: &str| e.eval_script(source).unwrap_or_else(|e| format!("error: {e}"));
    assert_eq!(eval("Temporal.Now.timeZoneId()"), "Test/Dst");
    assert_eq!(eval("Temporal.Now.zonedDateTimeISO().toString()"), "2020-06-01T12:00:00+02:00[Test/Dst]");
    assert_eq!(eval("new Date(2020, 5, 1, 12).toISOString()"), "2020-06-01T10:00:00.000Z");
    assert_eq!(eval("new Date(2020, 0, 1, 12).toISOString()"), "2020-01-01T11:00:00.000Z");
    assert_eq!(eval("new Date(Date.UTC(2020, 5, 1, 10)).getHours()"), "12");
    assert_eq!(eval("new Date(Date.UTC(2020, 5, 1)).getTimezoneOffset()"), "-120");
    assert_eq!(eval("new Date(Date.UTC(2020, 0, 1)).getTimezoneOffset()"), "-60");
    assert_eq!(eval("new Date(Date.UTC(2020, 5, 1, 10)).toString()"), "Mon Jun 01 2020 12:00:00 GMT+0200");
    assert_eq!(eval("new Date('2020-06-01T12:00:00').toISOString()"), "2020-06-01T10:00:00.000Z");
    assert_eq!(eval("new Date('2020-06-01T12:00:00Z').toISOString()"), "2020-06-01T12:00:00.000Z");
    assert_eq!(eval("new Date('2020-06-01').toISOString()"), "2020-06-01T00:00:00.000Z");
    assert_eq!(eval("Date.parse(new Date(1591005600000).toString())"), "1591005600000");
    // A local time in the gap uses the offset before the gap. A local time in the overlap is the first instant.
    assert_eq!(eval("new Date(2020, 2, 29, 2, 30).toISOString()"), "2020-03-29T01:30:00.000Z");
    assert_eq!(eval("new Date(2020, 9, 25, 2, 30).toISOString()"), "2020-10-25T00:30:00.000Z");
    let mut d = eval("const d = new Date(Date.UTC(2020, 2, 28, 11)); d.setDate(29); d.toISOString()");
    assert_eq!(d, "2020-03-29T10:00:00.000Z");
    d = eval("new Date(2020, 5, 1).getTime() === new Date(Date.UTC(2020, 4, 31, 22)).getTime()");
    assert_eq!(d, "true");
}

#[test]
fn date_with_a_named_system_time_zone_and_no_data_is_not_implemented() {
    let mut e = Engine::new();
    e.set_clock(Box::new(ZoneClock));
    assert!(matches!(e.eval_script("new Date(0).getHours()"), Err(EngineError::Unsupported(_))));
    assert_eq!(e.eval_script("new Date(0).getUTCHours()").unwrap(), "0");
}
