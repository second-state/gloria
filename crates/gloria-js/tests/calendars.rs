//! Temporal with calendars other than ISO 8601.

use gloria_js::Engine;

fn eval(source: &str) -> String {
    Engine::new().eval_script(source).unwrap_or_else(|e| format!("error: {e}"))
}

/// The fields of a date in a calendar.
fn fields(iso: &str, calendar: &str) -> String {
    eval(&format!(
        "const d = Temporal.PlainDate.from('{iso}').withCalendar('{calendar}'); [d.era, d.eraYear, d.year, d.month, d.monthCode, d.day].join()"
    ))
}

#[test]
fn fields_of_a_date() {
    assert_eq!(fields("2024-07-02", "gregory"), "ce,2024,2024,7,M07,2");
    assert_eq!(fields("2019-04-30", "japanese"), "heisei,31,2019,4,M04,30");
    assert_eq!(fields("2019-05-01", "japanese"), "reiwa,1,2019,5,M05,1");
    assert_eq!(fields("2024-07-02", "roc"), "roc,113,113,7,M07,2");
    assert_eq!(fields("2024-07-02", "buddhist"), "be,2567,2567,7,M07,2");
    assert_eq!(fields("2024-03-21", "indian"), "shaka,1946,1946,1,M01,1");
    assert_eq!(fields("2024-03-20", "persian"), "ap,1403,1403,1,M01,1");
    assert_eq!(fields("2023-09-12", "coptic"), "am,1740,1740,1,M01,1");
    assert_eq!(fields("2023-09-12", "ethiopic"), "am,2016,2016,1,M01,1");
    assert_eq!(fields("2023-09-12", "ethioaa"), "aa,7516,7516,1,M01,1");
    assert_eq!(fields("2024-03-15", "hebrew"), "am,5784,5784,7,M06,5");
    assert_eq!(fields("2024-02-15", "hebrew"), "am,5784,5784,6,M05L,6");
    assert_eq!(fields("2024-07-02", "islamic-civil"), "ah,1445,1445,12,M12,25");
    assert_eq!(fields("2024-07-02", "islamic-tbla"), "ah,1445,1445,12,M12,26");
    assert_eq!(fields("2023-04-01", "islamic-umalqura"), "ah,1444,1444,9,M09,10");
    // The Chinese and Dangi calendars have no eras.
    assert_eq!(fields("2023-04-01", "chinese"), ",,2023,3,M02L,11");
    assert_eq!(fields("2024-02-10", "dangi"), ",,2024,1,M01,1");
}

#[test]
fn the_leap_months_of_the_lunisolar_calendars() {
    // The year 1987 has a leap month after the month 6. The term of the sun is 10 minutes after midnight.
    assert_eq!(fields("1987-07-26", "chinese"), ",,1987,7,M06L,1");
    // In 2017 the leap month is different in China and in Korea, because the time zones are different.
    assert_eq!(fields("2017-07-23", "chinese"), ",,2017,7,M06L,1");
    assert_eq!(fields("2017-07-23", "dangi"), ",,2017,7,M06,1");
    assert_eq!(fields("2017-06-24", "dangi"), ",,2017,6,M05L,1");
    // These new moons are a small number of minutes before or after midnight.
    assert_eq!(fields("2012-08-17", "chinese"), ",,2012,8,M07,1");
    assert_eq!(fields("2018-11-08", "chinese"), ",,2018,10,M10,1");
    assert_eq!(fields("2033-12-22", "chinese"), ",,2033,12,M11L,1");
}

#[test]
fn a_date_from_fields() {
    let from = |bag: &str| eval(&format!("Temporal.PlainDate.from({bag}).toString()"));
    assert_eq!(from("{ calendar: 'hebrew', year: 5784, monthCode: 'M05L', day: 6 }"), "2024-02-15[u-ca=hebrew]");
    assert_eq!(from("{ calendar: 'japanese', era: 'reiwa', eraYear: 1, month: 4, day: 30 }"), "2019-04-30[u-ca=japanese]");
    assert_eq!(from("{ calendar: 'gregory', era: 'bc', eraYear: 44, month: 3, day: 15 }"), "-000043-03-15[u-ca=gregory]");
    assert_eq!(from("{ calendar: 'islamicc', year: 1445, month: 12, day: 25 }"), "2024-07-02[u-ca=islamic-civil]");
    // The Hebrew year 5785 has no leap month. The month Adar replaces it.
    assert_eq!(from("{ calendar: 'hebrew', year: 5785, monthCode: 'M05L', day: 6 }"), "2025-03-06[u-ca=hebrew]");
    let reject = eval("Temporal.PlainDate.from({ calendar: 'hebrew', year: 5785, monthCode: 'M05L', day: 6 }, { overflow: 'reject' })");
    assert!(reject.starts_with("error: uncaught RangeError"), "{reject}");
    assert!(from("{ calendar: 'gregory', era: 'ce', month: 3, day: 15 }").starts_with("error: uncaught TypeError"));
    assert!(from("{ calendar: 'islamic', year: 1445, month: 1, day: 1 }").starts_with("error: uncaught RangeError"));
}

#[test]
fn arithmetic() {
    let script = "const d = Temporal.PlainDate.from({ calendar: 'hebrew', year: 5784, monthCode: 'M05L', day: 30 });
        const e = Temporal.PlainDate.from({ calendar: 'hebrew', year: 5785, monthCode: 'M06', day: 29 });
        [d.add({ years: 1 }).monthCode, d.add({ months: 13 }).monthCode, d.until(e, { largestUnit: 'years' }).toString(), d.daysInYear, d.monthsInYear, d.inLeapYear].join()";
    assert_eq!(eval(script), "M06,M06,P12M29D,383,13,true");
    assert_eq!(eval("Temporal.PlainDate.from('2024-01-01[u-ca=hebrew]').until('2024-02-01').toString()"), "error: uncaught RangeError: The two dates have different calendars");
}

#[test]
fn year_month_and_month_day() {
    assert_eq!(eval("Temporal.PlainYearMonth.from({ calendar: 'hebrew', year: 5784, monthCode: 'M05L' }).toString()"), "2024-02-10[u-ca=hebrew]");
    assert_eq!(eval("Temporal.PlainMonthDay.from({ calendar: 'hebrew', monthCode: 'M05L', day: 1 }).toString()"), "1970-02-07[u-ca=hebrew]");
    assert_eq!(eval("Temporal.PlainMonthDay.from({ calendar: 'chinese', monthCode: 'M03L', day: 30 }).toString().slice(0, 4)"), "1955");
    assert_eq!(eval("Temporal.PlainMonthDay.from('2023-01-01[u-ca=hebrew]').monthCode"), "M04");
    assert!(eval("Temporal.PlainMonthDay.from('01-01[u-ca=hebrew]')").starts_with("error: uncaught RangeError"));
}

#[test]
fn a_chinese_year_outside_of_the_table_is_a_mean_year() {
    // 1800-01-01 is before the first day of the Chinese year 1800: it is in the year 1799.
    assert_eq!(eval("new Temporal.PlainDate(1800, 1, 1, 'chinese').year"), "1799");
    assert_eq!(eval("new Temporal.PlainDate(1800, 1, 1, 'chinese').toString()"), "1800-01-01[u-ca=chinese]");
    // The dates go to the calendar and back at the limits of Temporal.
    let source = "const d = new Temporal.PlainDate(-271821, 4, 19, 'chinese'); Temporal.PlainDate.from({ calendar: 'chinese', year: d.year, monthCode: d.monthCode, day: d.day }).equals(d)";
    assert_eq!(eval(source), "true");
}
