//! End-to-end tests of Temporal: source goes in, the value of the last expression comes out.

use gloria_js::{Engine, EngineError};

fn eval(src: &str) -> String {
    Engine::new().eval_script(src).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

#[test]
fn duration_text_and_balance() {
    assert_eq!(eval("Temporal.Duration.from('P1Y2M3W4DT5H6M7.5S').toString()"), "P1Y2M3W4DT5H6M7.5S");
    assert_eq!(eval("Temporal.Duration.from({ minutes: 130 }).round({ largestUnit: 'hour' }).toString()"), "PT2H10M");
    assert_eq!(eval("Temporal.Duration.from({ hours: 36 }).total('day')"), "1.5");
    assert_eq!(eval("Temporal.Duration.from('PT0.0000001S').negated().toString({ fractionalSecondDigits: 9 })"), "-PT0.000000100S");
    assert_eq!(eval("try { new Temporal.Duration(1, -1) } catch (e) { e instanceof RangeError }"), "true");
}

#[test]
fn duration_relative_to_a_date() {
    assert_eq!(eval("Temporal.Duration.from({ days: 40 }).round({ largestUnit: 'month', relativeTo: '2020-02-01' }).toString()"), "P1M11D");
    assert_eq!(eval("Temporal.Duration.from({ months: 1, hours: 10 }).total({ unit: 'months', relativeTo: '2020-01-31' })"), "1.0134408602150538");
    assert_eq!(eval("Temporal.Duration.compare({ months: 1 }, { days: 30 }, { relativeTo: '2021-02-01' })"), "-1");
}

#[test]
fn instant_uses_exact_nanoseconds() {
    assert_eq!(eval("new Temporal.Instant(8640000000000000000000n).toString()"), "+275760-09-13T00:00:00Z");
    assert_eq!(eval("Temporal.Instant.from('1969-12-31T23:59:59.999999999-00:00:00.000000001').epochNanoseconds"), "0");
    assert_eq!(eval("Temporal.Instant.fromEpochMilliseconds(-1).round({ smallestUnit: 'second', roundingMode: 'floor' }).epochMilliseconds"), "-1000");
    assert_eq!(eval("try { new Temporal.Instant(8640000000000000000001n) } catch (e) { e instanceof RangeError }"), "true");
    assert_eq!(eval("new Date(86400000).toTemporalInstant().toString()"), "1970-01-02T00:00:00Z");
}

#[test]
fn plain_types() {
    assert_eq!(eval("Temporal.PlainDate.from('2020-01-31').add({ months: 1 }).toString()"), "2020-02-29");
    assert_eq!(eval("var d = Temporal.PlainDate.from('2021-01-01'); d.weekOfYear + ',' + d.yearOfWeek + ',' + d.dayOfWeek"), "53,2020,5");
    assert_eq!(eval("Temporal.PlainDate.from('2019-01-31').until('2021-03-01', { largestUnit: 'year' }).toString()"), "P2Y1M1D");
    assert_eq!(eval("Temporal.PlainTime.from('23:59:59.9').round('second').toString()"), "00:00:00");
    assert_eq!(eval("Temporal.PlainDateTime.from('2020-02-29T12:00').with({ year: 2021 }).toString()"), "2021-02-28T12:00:00");
    assert_eq!(eval("Temporal.PlainYearMonth.from('2020-02').daysInMonth + Temporal.PlainMonthDay.from('--02-29').toString()"), "2902-29");
    assert_eq!(eval("try { Temporal.PlainDate.from('2020-01-01[u-ca=martian]') } catch (e) { e instanceof RangeError }"), "true");
}

#[test]
fn zoned_date_time_with_utc_and_offsets() {
    assert_eq!(eval("Temporal.ZonedDateTime.from('2020-01-01T00:00+01:00[+01:00]').toInstant().toString()"), "2019-12-31T23:00:00Z");
    assert_eq!(eval("new Temporal.ZonedDateTime(0n, 'utc').add({ days: 1, hours: 1 }).toString()"), "1970-01-02T01:00:00+00:00[UTC]");
    assert_eq!(eval("Temporal.ZonedDateTime.from('2020-01-01T00:00[UTC]').until('2020-03-01T12:00[UTC]', { largestUnit: 'month' }).toString()"), "P2MT12H");
    assert_eq!(eval("try { Temporal.ZonedDateTime.from('2020-01-01T00:00+02:00[+01:00]') } catch (e) { e instanceof RangeError }"), "true");
}

#[test]
fn named_time_zone_is_unsupported() {
    let r = Engine::new().eval_script("Temporal.ZonedDateTime.from('2020-01-01T00:00[Europe/London]')");
    assert!(matches!(r, Err(EngineError::Unsupported(_))), "{r:?}");
    // A time zone annotation that the type does not use needs no database.
    assert_eq!(eval("Temporal.PlainDate.from('2020-01-01T00:00[Europe/London]').toString()"), "2020-01-01");
}
