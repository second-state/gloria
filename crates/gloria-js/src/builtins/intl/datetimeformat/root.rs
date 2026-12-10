//! The date and time data of the root locale: the data that the engine uses when the host gives none.
//!
//! The patterns are the patterns of the root locale of CLDR. The names are the minimum:
//! a month is its month code, an era is its era code, and the days of the week are English abbreviations.

use super::super::data::DateTimeData;
use crate::builtins::temporal::Calendar;

/// The skeletons and the patterns of the root locale for the Gregorian calendar.
const FORMATS: [(&str, &str); 44] = [
    ("Bh", "h B"),
    ("Bhm", "h:mm B"),
    ("Bhms", "h:mm:ss B"),
    ("d", "d"),
    ("E", "ccc"),
    ("EBhm", "E h:mm B"),
    ("EBhms", "E h:mm:ss B"),
    ("Ed", "d, E"),
    ("Ehm", "E h:mm a"),
    ("EHm", "E HH:mm"),
    ("Ehms", "E h:mm:ss a"),
    ("EHms", "E HH:mm:ss"),
    ("Gy", "G y"),
    ("GyMd", "G y-MM-dd"),
    ("GyMMM", "G y MMM"),
    ("GyMMMd", "G y MMM d"),
    ("GyMMMEd", "G y MMM d, E"),
    ("h", "h a"),
    ("H", "HH"),
    ("hm", "h:mm a"),
    ("Hm", "HH:mm"),
    ("hms", "h:mm:ss a"),
    ("Hms", "HH:mm:ss"),
    ("hmsv", "h:mm:ss a v"),
    ("Hmsv", "HH:mm:ss v"),
    ("hmv", "h:mm a v"),
    ("Hmv", "HH:mm v"),
    ("M", "L"),
    ("Md", "MM-dd"),
    ("MEd", "MM-dd, E"),
    ("MMM", "LLL"),
    ("MMMd", "MMM d"),
    ("MMMEd", "MMM d, E"),
    ("MMMMd", "MMMM d"),
    ("ms", "mm:ss"),
    ("y", "y"),
    ("yM", "y-MM"),
    ("yMd", "y-MM-dd"),
    ("yMEd", "y-MM-dd, E"),
    ("yMMM", "y MMM"),
    ("yMMMd", "y MMM d"),
    ("yMMMEd", "y MMM d, E"),
    ("yMMMM", "y MMMM"),
    ("yMMMMd", "y MMMM d"),
];

/// The data of the root locale for a calendar.
pub fn data(cal: Calendar) -> DateTimeData {
    // A calendar with eras shows the era with the year. The Chinese and Dangi calendars show the related ISO year.
    let lunisolar = matches!(cal, Calendar::Chinese | Calendar::Dangi);
    let with_era = !lunisolar && !matches!(cal, Calendar::Iso | Calendar::Gregory);
    let year = |pattern: &str| -> String {
        if lunisolar {
            pattern.replace('y', "r")
        } else if with_era && pattern.contains('y') && !pattern.contains('G') {
            format!("G {pattern}")
        } else {
            pattern.to_string()
        }
    };
    let days: Vec<String> = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].map(String::from).to_vec();
    let periods = vec![("am".to_string(), "AM".to_string()), ("pm".to_string(), "PM".to_string())];
    DateTimeData {
        weekdays: [days.clone(), days.clone(), days],
        day_periods: [periods.clone(), periods.clone(), periods],
        date_formats: ["y MMMM d, EEEE", "y MMMM d", "y MMM d", "y-MM-dd"].map(year),
        time_formats: ["HH:mm:ss zzzz", "HH:mm:ss z", "HH:mm:ss", "HH:mm"].map(String::from),
        date_time_formats: ["{1} {0}"; 4].map(String::from),
        date_time_style_formats: ["{1} {0}"; 4].map(String::from),
        available_formats: FORMATS.iter().map(|(skeleton, pattern)| (skeleton.to_string(), year(pattern))).collect(),
        interval_fallback: "{0} \u{2013} {1}".into(),
        ..Default::default()
    }
}
