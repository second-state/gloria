//! The host interface for locale data.
//!
//! The engine has the algorithms of ECMA-402 and no locale data. The host gives the data through `LocaleData`
//! (`Engine::set_locale_data`). The records are plain structs. They do not depend on the file format of CLDR.
//!
//! Rules of the interface:
//! - `available_locales` gives canonical language tags without extensions. The engine negotiates against this list.
//! - Each other method gets a locale from this list. The host returns the full record for this locale: the host
//!   resolves the inheritance between its locales.
//! - `None` means "no data". The engine then uses the root data that each service has in the engine
//!   (for example `NumberData::root`). The root data is the language-neutral minimum, with English words where
//!   a word is necessary. The engine never guesses the data of a locale.
//! - Without a host, the only available locale is `en`, with the root data.
//!
//! Some strings are patterns. The syntax of each pattern is given at its field.

pub use super::collator::comparer;

/// The plural categories of CLDR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl PluralCategory {
    pub const ALL: [PluralCategory; 6] = [PluralCategory::Zero, PluralCategory::One, PluralCategory::Two, PluralCategory::Few, PluralCategory::Many, PluralCategory::Other];

    pub fn name(self) -> &'static str {
        match self {
            PluralCategory::Zero => "zero",
            PluralCategory::One => "one",
            PluralCategory::Two => "two",
            PluralCategory::Few => "few",
            PluralCategory::Many => "many",
            PluralCategory::Other => "other",
        }
    }

    pub fn from_name(name: &str) -> Option<PluralCategory> {
        PluralCategory::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// The width of a text: the `style` option of many services.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Width {
    Long,
    Short,
    Narrow,
}

impl Width {
    pub fn name(self) -> &'static str {
        match self {
            Width::Long => "long",
            Width::Short => "short",
            Width::Narrow => "narrow",
        }
    }

    pub fn from_name(name: &str) -> Option<Width> {
        [Width::Long, Width::Short, Width::Narrow].into_iter().find(|w| w.name() == name)
    }
}

/// The data that the host supplies. Each method has a default that returns "no data", thus a host implements
/// only the services that it has data for.
pub trait LocaleData {
    /// The locales that the host has data for: canonical tags without extensions, for example `en`, `zh-Hant-TW`.
    fn available_locales(&self) -> Vec<String>;

    /// The locale of the user. It must be in `available_locales`. If it is not, the engine uses the first available locale.
    fn default_locale(&self) -> String {
        "en".to_string()
    }

    /// The likely subtags of a key (UTS 35, section 4.3). A key is `language`, `language-Script`, `language-REGION`,
    /// `language-Script-REGION`, or the same with the language `und`. The result is a full `language-Script-REGION` tag.
    fn likely_subtags(&self, _key: &str) -> Option<String> {
        None
    }

    /// The preferences of a locale that are not text: numbering systems, calendars, hour cycles, week data.
    /// This method gets any canonical `language[-Script][-REGION]` tag, not only an available locale:
    /// `Intl.Locale` asks for the preferences of each locale. The host adds the likely subtags that it needs.
    fn locale_info(&self, _locale: &str) -> Option<LocaleInfo> {
        None
    }

    /// The values that `Intl.supportedValuesOf` gives for `calendar`, `collation`, `currency`, and `timeZone`.
    /// The engine sorts the list. The engine has the lists for `numberingSystem` and `unit`.
    fn supported_values(&self, _key: &str) -> Option<Vec<String>> {
        None
    }

    // ---- Number formats (NumberFormat, PluralRules, and the services that format numbers) ----

    /// The symbols and patterns of a locale for one numbering system (for example `latn`).
    fn numbers(&self, _locale: &str, _numbering_system: &str) -> Option<NumberData> {
        None
    }

    /// The names and symbols of one currency. `currency` is an ISO 4217 code in upper case.
    fn currency(&self, _locale: &str, _currency: &str) -> Option<CurrencyData> {
        None
    }

    /// The patterns of one unit. `unit` is a simple unit identifier of ECMA-402, for example `kilometer`.
    /// The engine also asks for `x-per-y` (for example `kilometer-per-hour`): a host that has no pattern
    /// for the pair returns `None`, and the engine then joins the patterns of the two units.
    fn unit(&self, _locale: &str, _unit: &str, _width: Width) -> Option<UnitData> {
        None
    }

    // ---- Plural rules ----

    fn plural_rules(&self, _locale: &str) -> Option<PluralData> {
        None
    }

    // ---- Lists ----

    fn list_patterns(&self, _locale: &str, _kind: ListKind, _width: Width) -> Option<ListPatterns> {
        None
    }

    // ---- Relative times ----

    /// The patterns of one unit: `second`, `minute`, `hour`, `day`, `week`, `month`, `quarter`, or `year`.
    fn relative_time(&self, _locale: &str, _unit: &str, _width: Width) -> Option<RelativeTimeData> {
        None
    }

    // ---- Display names ----

    /// The name of a code in a locale. `None` means that the locale has no name for the code.
    fn display_name(&self, _locale: &str, _kind: DisplayNameKind, _width: Width, _code: &str) -> Option<String> {
        None
    }

    /// The patterns that join the names of the parts of a locale.
    fn display_patterns(&self, _locale: &str) -> Option<DisplayPatterns> {
        None
    }

    // ---- Collation ----

    /// The collation types that a locale has, for the `co` key, without `standard` and `search`. The host lists a type
    /// only if it gives the data for it. `None` means that the host has no collation data: the engine then uses
    /// an order that it calculates (see `collator/simple.rs`).
    fn collation_types(&self, _locale: &str) -> Option<Vec<String>> {
        None
    }

    /// The root collation of CLDR. A host that gives no root gets the calculated order for each locale.
    fn collation_root(&self) -> Option<&'static CollationRoot> {
        None
    }

    /// The changes of one collation type to the root collation. `collation` is a type of `collation_types`,
    /// `standard` for the default of the locale, or `search`. `None` means that the order is the root collation.
    fn collation_table(&self, _locale: &str, _collation: &str) -> Option<&'static CollationTable> {
        None
    }

    // ---- Dates and times ----

    /// The names and the patterns of one calendar in a locale. `calendar` is a calendar type of ECMA-402
    /// (`gregory`, `islamic-umalqura`, ...). The engine asks for `gregory` when the calendar is `iso8601`.
    fn date_time(&self, _locale: &str, _calendar: &str) -> Option<DateTimeData> {
        None
    }

    /// The patterns of a UTC offset in a locale.
    fn time_zone_formats(&self, _locale: &str) -> Option<TimeZoneFormats> {
        None
    }

    /// The name of a time zone in a locale. `time_zone` is an identifier of the time zone data of the host, or `UTC`.
    /// `epoch_seconds` is the instant of the name: the name of a time zone can change. `None` means that the locale has
    /// no name of this kind. The engine then writes the UTC offset.
    fn time_zone_name(&self, _locale: &str, _time_zone: &str, _epoch_seconds: i64, _kind: ZoneNameKind) -> Option<String> {
        None
    }
}

// ---- Locale preferences (owner: locale.rs and mod.rs) ----

/// The preferences of a locale. Each list has the preferred value first.
#[derive(Clone, Debug, PartialEq)]
pub struct LocaleInfo {
    /// The numbering systems that the locale prefers, for example `["latn"]`. The first is the default of the locale.
    pub numbering_systems: Vec<String>,
    /// Calendars in the order of preference, for example `["gregory"]`.
    pub calendars: Vec<String>,
    /// Collation types that the locale has, without `standard` and `search`.
    pub collations: Vec<String>,
    /// Hour cycles: `h11`, `h12`, `h23`, `h24`.
    pub hour_cycles: Vec<String>,
    /// The time zones of the region of the locale, sorted. Empty when the locale has no region.
    pub time_zones: Vec<String>,
    /// The direction of the script of the locale: true is right to left. `None` when the script or its direction is not known.
    pub right_to_left: Option<bool>,
    /// The first day of the week: 1 is Monday, 7 is Sunday.
    pub first_day: u8,
    /// The days of the weekend, sorted. 1 is Monday, 7 is Sunday.
    pub weekend: Vec<u8>,
}

impl LocaleInfo {
    /// The data of the root locale.
    pub fn root() -> LocaleInfo {
        LocaleInfo {
            numbering_systems: vec!["latn".into()],
            calendars: vec!["gregory".into()],
            collations: vec!["emoji".into(), "eor".into()],
            hour_cycles: vec!["h23".into()],
            time_zones: Vec::new(),
            right_to_left: Some(false),
            first_day: 1,
            weekend: vec![6, 7],
        }
    }
}

// ---- Number formats (owner: numberformat.rs) ----

/// The number symbols and patterns of one locale and one numbering system.
#[derive(Clone, Debug, PartialEq)]
pub struct NumberData {
    pub decimal: String,
    pub group: String,
    pub percent_sign: String,
    pub plus_sign: String,
    pub minus_sign: String,
    pub exponential: String,
    pub per_mille: String,
    pub infinity: String,
    pub nan: String,
    pub approximately_sign: String,
    /// The separator between hours, minutes, and seconds (DurationFormat).
    pub time_separator: String,
    /// A group separator appears only when the first group has this number of digits at least. Usually 1.
    pub minimum_grouping_digits: u8,
    /// The patterns are LDML number patterns (UTS 35, part 3, section 3), for example `#,##0.###` or `¤#,##0.00;(¤#,##0.00)`.
    /// The engine reads the group sizes and the text before and after the digits from a pattern.
    pub decimal_pattern: String,
    pub percent_pattern: String,
    pub scientific_pattern: String,
    pub currency_pattern: String,
    pub accounting_pattern: String,
    /// Compact notation. A magnitude without an entry, or with the pattern `0`, has no compact form.
    pub compact_short: Vec<CompactPattern>,
    pub compact_long: Vec<CompactPattern>,
    /// The pattern of a range: `{0}` is the start, `{1}` is the end.
    pub range_pattern: String,
    /// The text between a currency symbol that ends with a letter and a digit next to it. Usually a no-break space.
    pub currency_spacing: String,
    /// The patterns for a currency name by plural category: `{0}` is the number, `{1}` is the name.
    pub currency_name_patterns: Vec<(PluralCategory, String)>,
}

impl NumberData {
    /// The data of the root locale.
    pub fn root() -> NumberData {
        let compact: Vec<CompactPattern> = [(3, "K"), (6, "M"), (9, "G"), (12, "T")]
            .iter()
            .flat_map(|(m, s)| (0..3u8).map(move |i| CompactPattern { magnitude: m + i, plural: PluralCategory::Other, pattern: format!("{}{s}", "0".repeat(i as usize + 1)) }))
            .collect();
        NumberData {
            decimal: ".".into(),
            group: ",".into(),
            percent_sign: "%".into(),
            plus_sign: "+".into(),
            minus_sign: "-".into(),
            exponential: "E".into(),
            per_mille: "\u{2030}".into(),
            infinity: "\u{221e}".into(),
            nan: "NaN".into(),
            approximately_sign: "~".into(),
            time_separator: ":".into(),
            minimum_grouping_digits: 1,
            decimal_pattern: "#,##0.###".into(),
            percent_pattern: "#,##0%".into(),
            scientific_pattern: "#E0".into(),
            currency_pattern: "\u{a4}\u{a0}#,##0.00".into(),
            accounting_pattern: "\u{a4}\u{a0}#,##0.00".into(),
            compact_short: compact.clone(),
            compact_long: compact,
            range_pattern: "{0}\u{2013}{1}".into(),
            currency_spacing: "\u{a0}".into(),
            currency_name_patterns: vec![(PluralCategory::Other, "{0} {1}".into())],
        }
    }
}

/// One compact pattern. It applies to numbers whose first digit has the exponent `magnitude` (3 is a thousand)
/// and to one plural category. A category without an entry uses the entry of `other`.
/// The pattern is an LDML number pattern: the number of `0` gives the number of integer digits, for example `0K` or `00 thousand`.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactPattern {
    pub magnitude: u8,
    pub plural: PluralCategory,
    pub pattern: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CurrencyData {
    /// The symbol for `currencyDisplay: "symbol"`, for example `US$`.
    pub symbol: String,
    /// The symbol for `currencyDisplay: "narrowSymbol"`, for example `$`.
    pub narrow_symbol: String,
    /// The names for `currencyDisplay: "name"` by plural category, for example `US dollars`.
    /// A category without an entry uses the entry of `other`. An empty list means that the locale has no name.
    pub names: Vec<(PluralCategory, String)>,
    /// The number of fraction digits (ISO 4217 minor unit).
    pub digits: u8,
}

impl CurrencyData {
    /// The data without a host: the code is the symbol and the name, and the currency has 2 fraction digits.
    pub fn root(code: &str) -> CurrencyData {
        CurrencyData { symbol: code.to_string(), narrow_symbol: code.to_string(), names: Vec::new(), digits: 2 }
    }
}

/// The patterns of one unit for one width. `{0}` is the number.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitData {
    /// The patterns by plural category. A category without an entry uses the entry of `other`.
    pub patterns: Vec<(PluralCategory, String)>,
    /// The pattern when the unit is the second part of `x per y`, for example `{0} per hour`. `{0}` is the first part.
    pub per_unit_pattern: Option<String>,
    /// The pattern of `x per y` of the locale for this width, for a second unit without `per_unit_pattern`:
    /// `{0}` is the first part, `{1}` is the name of the second unit. For example `{0}/{1}`.
    pub compound_per_pattern: String,
}

impl UnitData {
    /// The data without a host: the identifier of the unit is its name.
    pub fn root(unit: &str) -> UnitData {
        UnitData { patterns: vec![(PluralCategory::Other, format!("{{0}} {unit}"))], per_unit_pattern: None, compound_per_pattern: "{0}/{1}".into() }
    }
}

// ---- Plural rules (owner: pluralrules.rs) ----

/// The plural rules of one locale. A rule is a condition in the syntax of UTS 35, part 3, section 5.1,
/// without the samples, for example `i = 1 and v = 0`. The category `other` has no condition and is not in the lists.
/// The engine uses the first condition that is true.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PluralData {
    pub cardinal: Vec<(PluralCategory, String)>,
    pub ordinal: Vec<(PluralCategory, String)>,
    /// Plural ranges: the category of the start, the category of the end, and the category of the range.
    /// A pair without an entry has the category of the end.
    pub ranges: Vec<(PluralCategory, PluralCategory, PluralCategory)>,
}

impl PluralData {
    /// The data of the root locale, with the rules of English: a word is necessary for the root data of other services.
    pub fn root() -> PluralData {
        PluralData {
            cardinal: vec![(PluralCategory::One, "i = 1 and v = 0".into())],
            ordinal: vec![
                (PluralCategory::One, "n % 10 = 1 and n % 100 != 11".into()),
                (PluralCategory::Two, "n % 10 = 2 and n % 100 != 12".into()),
                (PluralCategory::Few, "n % 10 = 3 and n % 100 != 13".into()),
            ],
            ranges: Vec::new(),
        }
    }
}

// ---- Lists (owner: listformat.rs) ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListKind {
    Conjunction,
    Disjunction,
    Unit,
}

/// The patterns of a list. `{0}` and `{1}` are the two parts that the pattern joins.
#[derive(Clone, Debug, PartialEq)]
pub struct ListPatterns {
    pub start: String,
    pub middle: String,
    pub end: String,
    pub pair: String,
}

// ---- Relative times (owner: relativetimeformat.rs) ----

/// The patterns of one unit for one width. `{0}` is the number.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RelativeTimeData {
    /// Names for a fixed offset, for `numeric: "auto"`: for example (-1, "yesterday"), (0, "today").
    pub named: Vec<(i8, String)>,
    pub past: Vec<(PluralCategory, String)>,
    pub future: Vec<(PluralCategory, String)>,
}

// ---- Display names (owner: displaynames.rs) ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisplayNameKind {
    /// The code is a language identifier, for example `en` or `en-GB`.
    Language,
    Region,
    Script,
    Currency,
    Calendar,
    /// The code is a field name of ECMA-402, for example `weekOfYear`.
    DateTimeField,
}

/// `{0}` is the language. `{1}` is the list of the other parts.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayPatterns {
    /// For example `{0} ({1})`.
    pub locale_pattern: String,
    /// The pattern that joins two of the other parts, for example `{0}, {1}`.
    pub separator_pattern: String,
}

// ---- Collation (owner: collator.rs) ----

/// The root collation of CLDR (UTS 35, part 5, section 2): the collation elements of each character, and the ranks of the
/// parts of the order. The engine reads the table in its place: it makes no copy.
///
/// A collation element has a primary weight of 32 bits, a secondary weight of 16 bits, and a tertiary weight of 16 bits.
/// - Primary: the high 16 bits are the rank of a root weight. The low 16 bits are for the weights that a tailoring puts
///   after the root weight.
/// - Secondary: the high 9 bits are the code of a root weight. The code of a letter is below 16, and 2 is the usual
///   code. The code of an accent is above 16. The low 7 bits are for a tailoring.
/// - Tertiary: the high 2 bits are the case (0 lower, 1 mixed, 2 upper), the next 6 bits are the root weight (5 is the
///   usual weight), and the low 8 bits are for a tailoring.
#[derive(Debug)]
pub struct CollationRoot {
    pub table: &'static CollationTable,
    /// The ranges of the unified ideographs. Their order is the order of the ranges, then of the code points.
    pub han: &'static [(u32, u32)],
    /// The rank of the first ideograph. 65536 ideographs have one rank.
    pub han_rank: u16,
    /// The rank of the first code point without data. 65536 code points have one rank.
    pub unassigned_rank: u16,
    /// The first rank of the digits. No character has this rank: the numeric order uses it.
    pub digit_rank: u16,
    /// The last rank of the punctuation. The ranks from 2 to this one are the variable elements (`ignorePunctuation`).
    pub last_variable_rank: u16,
}

/// The collation elements of the characters of the root, or of the characters that a tailoring changes.
/// `scripts/locale_data/collation.py` writes these tables. Data that is not correct gives a wrong order, not a panic.
///
/// A value is a number of 16 bits for one or more collation elements:
/// - 0: the table has no data for the character.
/// - 1 to 0x9FFF: one element with the primary weight `base + value * unit` and the usual other weights.
/// - From 0xA000: an index. The first indexes are the elements of `ces32`, the next are the elements of `ces64`, and the
///   next are the entries of `offsets`. Such an entry is the start of a record in `strings`.
///
/// The first unit of a record has the kind in the high 4 bits and a count `n` in the low 12 bits:
/// - 0: `n` values follow. The element list of the character is the lists of these values.
/// - 1: the value of the character alone, then `n` contexts. The first context that matches is the correct one. A
///   context has a unit with the number of characters before (4 bits), the number of characters after (6 bits), and the
///   number of the UTF-16 units of the two (6 bits); then its value; then the units.
/// - 2: the value of the character alone, then `n` ranges of characters (first, last). The character changes its place
///   with a character of these ranges that follows it (the vowels that Thai writes before the consonant).
#[derive(Debug)]
pub struct CollationTable {
    /// The first code point of each range, sorted.
    pub starts: &'static [u32],
    /// The number of code points of each range.
    pub lengths: &'static [u16],
    /// For each range: the index in `values` of its first code point. If the high bit is set, the low bits are the
    /// value of the first code point, and each next code point has the next value.
    pub data: &'static [u32],
    pub values: &'static [u16],
    /// Elements with weights of the root only: the rank (16 bits), the secondary code (8 bits; 16 less for an accent),
    /// and the case with the tertiary weight (8 bits).
    pub ces32: &'static [u32],
    /// Elements with all weights: primary, secondary, tertiary.
    pub ces64: &'static [u64],
    pub offsets: &'static [u32],
    pub strings: &'static [u16],
    pub base: u32,
    pub unit: u32,
    /// The default of the `caseFirst` option: `upper`, `lower`, or `false`.
    pub case_first: Option<&'static str>,
    /// The accents compare from the end of the string (French of Canada).
    pub backwards: bool,
    /// The default of the `ignorePunctuation` option.
    pub shifted: bool,
    /// The order of the scripts: the last rank of each part, and the distance that its ranks move.
    pub reorder: &'static [(u16, i32)],
}

// ---- Dates and times (owner: datetimeformat.rs) ----

/// Names for the three widths: `long`, `short`, and `narrow`, in this order.
pub type Widths<T> = [T; 3];

/// The names and the patterns of one calendar in one locale.
///
/// A pattern is an LDML date format pattern (UTS 35, part 4, section 8), for example `EEEE, MMMM d, y`.
/// A skeleton is a pattern with fields only, in the canonical order, for example `yMMMEd`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DateTimeData {
    /// The names of the months in a date, by width. The order is the order of the month numbers of CLDR.
    /// The Hebrew calendar has 14 names: the 13 months of a leap year (`Adar I` is the month 6, `Adar` is the month 7),
    /// and then the name of the month 7 in a leap year (`Adar II`).
    pub months: Widths<Vec<String>>,
    /// The names of the months without a date.
    pub standalone_months: Widths<Vec<String>>,
    /// The pattern of a leap month of the Chinese and Dangi calendars for the three widths, and then for a month number.
    /// `{0}` is the name or the number of the month. An empty pattern means that the locale has none.
    pub leap_month_patterns: [String; 4],
    /// The names of the days of the week in a date, by width. Sunday is first.
    pub weekdays: Widths<Vec<String>>,
    /// The names of the days of the week without a date.
    pub standalone_weekdays: Widths<Vec<String>>,
    /// The names of the eras, by width: the era code of ECMA-402 (`ce`, `reiwa`, `ah`) and the name.
    pub eras: Widths<Vec<(String, String)>>,
    /// The names of the day periods, by width: the identifier of CLDR (`am`, `pm`, `noon`, `morning1`, ...) and the name.
    pub day_periods: Widths<Vec<(String, String)>>,
    /// The day periods of the locale: the identifier, the first minute of the day, and the minute after the last minute.
    /// A period can go through midnight: then the first minute is larger than the last minute.
    pub day_period_rules: Vec<(String, u16, u16)>,
    /// The 60 names of the years of the Chinese and Dangi calendars. The first name is the name of the year 1984.
    pub cyclic_years: Vec<String>,
    /// The patterns of the date styles `full`, `long`, `medium`, and `short`.
    pub date_formats: [String; 4],
    /// The patterns of the time styles `full`, `long`, `medium`, and `short`.
    pub time_formats: [String; 4],
    /// The patterns that join a date and a time, by the style of the date. `{1}` is the date. `{0}` is the time.
    /// The engine uses them for a format from component options.
    pub date_time_formats: [String; 4],
    /// The same, for a format from `dateStyle` and `timeStyle` (for example `{1} 'at' {0}`).
    pub date_time_style_formats: [String; 4],
    /// The patterns that the locale has: a skeleton and its pattern.
    pub available_formats: Vec<(String, String)>,
    /// The patterns that add a field to a pattern: the name of the field in CLDR (`Era`, `Timezone`, `Day-Of-Week`, ...)
    /// and the pattern. `{0}` is the pattern. `{1}` is the field.
    pub append_items: Vec<(String, String)>,
    /// The patterns of a range: a skeleton, the largest field that is different between the two dates
    /// (`G`, `y`, `M`, `d`, `a`, `B`, `h`, `H`, `m`), and the pattern, for example (`yMMMd`, `d`, `MMM d – d, y`).
    pub interval_formats: Vec<(String, char, String)>,
    /// The pattern of a range that has no pattern in `interval_formats`. `{0}` is the start. `{1}` is the end.
    pub interval_fallback: String,
}

/// The patterns of a UTC offset.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeZoneFormats {
    /// `{0}` is the offset, for example `GMT{0}`.
    pub gmt_format: String,
    /// The text of the offset zero, for example `GMT`.
    pub gmt_zero_format: String,
    /// The pattern of a positive offset and of a negative offset, with a semicolon between them: `+HH:mm;-HH:mm`.
    pub hour_format: String,
}

impl TimeZoneFormats {
    /// The data of the root locale.
    pub fn root() -> TimeZoneFormats {
        TimeZoneFormats { gmt_format: "GMT{0}".into(), gmt_zero_format: "GMT".into(), hour_format: "+HH:mm;-HH:mm".into() }
    }
}

/// The kind of a time zone name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoneNameKind {
    /// The name for all of the year: `Pacific Time`.
    LongGeneric,
    /// `Pacific Standard Time`.
    LongStandard,
    /// `Pacific Daylight Time`.
    LongDaylight,
    /// `PT`.
    ShortGeneric,
    /// `PST`.
    ShortStandard,
    /// `PDT`.
    ShortDaylight,
}
