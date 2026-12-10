//! `Intl.DateTimeFormat`, and the `toLocaleString` methods of `Date` and of the Temporal types.
//!
//! - `pattern.rs` selects the pattern for the options: the skeleton matching of UTS 35 with the patterns of the locale.
//! - `fields.rs` calculates the fields of a value in the calendar and the time zone, and writes each field.
//! - `range.rs` formats a range with the interval patterns of the locale.
//! - `root.rs` has the data that the engine uses when the host gives none.
//!
//! The calendars are the calendars of Temporal (`temporal/noniso.rs`). The time zones are the time zones of Temporal:
//! a named time zone needs the time zone data of the host.
//! Limits:
//! - The `basic` format matcher is the `best fit` matcher.
//! - A pattern of CLDR can ask for a second numbering system for one field (`d=hanidays`). The engine ignores it.
//! - A time zone that has no name in the locale shows its UTC offset. The engine does not make a name from a city.
//! - The output has a space where a pattern of CLDR has U+202F (NARROW NO-BREAK SPACE), as in the browsers.
//! - "Daylight saving time" is a rule of the engine (`fields.rs`), because the time zone data has no value for it.

mod fields;
mod pattern;
mod range;
mod root;

use std::rc::Rc;

use super::data::{DateTimeData, LocaleInfo};
use super::tag;
use super::*;
use crate::builtins::temporal::{self, Calendar, IsoDate, TemporalData, Time, TimeZone};
use fields::Fields;
use pattern::{Generator, Skeleton, Token};

const PROTO: &str = "IntlDateTimeFormatPrototype";
const CTOR: &str = "IntlDateTimeFormat";

// The formats of one object. Each kind of value has its format.
const BEST: usize = 0;
const PLAIN_DATE: usize = 1;
const YEAR_MONTH: usize = 2;
const MONTH_DAY: usize = 3;
const PLAIN_TIME: usize = 4;
const PLAIN_DATE_TIME: usize = 5;
const INSTANT: usize = 6;

/// The internal slots.
pub struct DateTimeFormat {
    pub locale: String,
    /// The available locale that gives the data.
    data_locale: String,
    cal: Calendar,
    numbering_system: String,
    digits: [char; 10],
    tz: TimeZone,
    /// The pattern letter of the hour cycle: `K` (h11), `h` (h12), `H` (h23), or `k` (h24).
    hour_letter: char,
    date_style: Option<usize>,
    time_style: Option<usize>,
    /// The pattern of each kind of value. `None` when the options do not permit the kind.
    formats: [Option<Vec<Token>>; 7],
    data: Rc<DateTimeData>,
    generator: Generator,
}

/// The fields that a set of options must have (the `required` argument of CreateDateTimeFormat).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Required {
    Date,
    Time,
    YearMonth,
    MonthDay,
    Any,
}

/// The fields that a format gets when the options have none (the `defaults` argument of CreateDateTimeFormat).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Defaults {
    Date,
    Time,
    YearMonth,
    MonthDay,
    All,
    Zoned,
}

// The component options, in the order in which the constructor reads them. The value of an option is the position
// of its text in the list, plus one. Zero means that the option is not given.
const WEEKDAY: usize = 0;
const ERA: usize = 1;
const YEAR: usize = 2;
const MONTH: usize = 3;
const DAY: usize = 4;
const DAY_PERIOD: usize = 5;
const HOUR: usize = 6;
const MINUTE: usize = 7;
const SECOND: usize = 8;
const FRACTION: usize = 9;
const ZONE_NAME: usize = 10;
const TEXT: [&str; 3] = ["narrow", "short", "long"];
const NUMBER: [&str; 2] = ["2-digit", "numeric"];
const COMPONENTS: [(&str, &[&str]); 11] = [
    ("weekday", &TEXT),
    ("era", &TEXT),
    ("year", &NUMBER),
    ("month", &["2-digit", "numeric", "narrow", "short", "long"]),
    ("day", &NUMBER),
    ("dayPeriod", &TEXT),
    ("hour", &NUMBER),
    ("minute", &NUMBER),
    ("second", &NUMBER),
    ("fractionalSecondDigits", &["1", "2", "3"]),
    ("timeZoneName", &["short", "long", "shortOffset", "longOffset", "shortGeneric", "longGeneric"]),
];
const STYLES: [&str; 4] = ["full", "long", "medium", "short"];
const HOUR_CYCLES: [(&str, char); 4] = [("h11", 'K'), ("h12", 'h'), ("h23", 'H'), ("h24", 'k')];

type Components = [u8; 11];

/// The pattern letter and the number of letters of a component option.
fn component_field(i: usize, value: u8, hour_letter: char) -> (char, u8) {
    match i {
        WEEKDAY => ('E', [5, 3, 4][value as usize - 1]),
        ERA => ('G', [5, 1, 4][value as usize - 1]),
        YEAR => ('y', 3 - value),
        MONTH => ('M', [2, 1, 5, 3, 4][value as usize - 1]),
        DAY => ('d', 3 - value),
        DAY_PERIOD => ('B', [5, 1, 4][value as usize - 1]),
        HOUR => (hour_letter, 3 - value),
        MINUTE => ('m', 3 - value),
        SECOND => ('s', 3 - value),
        FRACTION => ('S', value),
        _ => (['z', 'z', 'O', 'O', 'v', 'v'][value as usize - 1], if value.is_multiple_of(2) { 4 } else { 1 }),
    }
}

/// The component options that a pattern shows.
fn components_of(tokens: &[Token]) -> Components {
    let mut out = [0; 11];
    let text = |len: u8| match len {
        4 => 3,
        5 => 1,
        _ => 2,
    };
    let number = |len: u8| if len == 2 { 1 } else { 2 };
    for token in tokens {
        let Token::Field(letter, len) = *token else { continue };
        match letter {
            'E' | 'c' | 'e' => out[WEEKDAY] = text(len),
            'G' => out[ERA] = text(len),
            'y' | 'Y' | 'u' | 'r' | 'U' => out[YEAR] = out[YEAR].max(if letter == 'U' { 2 } else { number(len) }),
            'M' | 'L' => out[MONTH] = if len <= 2 { number(len) } else { text(len) + 2 },
            'd' => out[DAY] = number(len),
            'B' | 'b' => out[DAY_PERIOD] = text(len),
            'h' | 'H' | 'K' | 'k' => out[HOUR] = number(len),
            'm' => out[MINUTE] = number(len),
            's' => out[SECOND] = number(len),
            'S' => out[FRACTION] = len.min(3),
            'z' => out[ZONE_NAME] = if len >= 4 { 2 } else { 1 },
            'O' | 'Z' | 'X' | 'x' | 'V' => out[ZONE_NAME] = if len >= 4 { 4 } else { 3 },
            'v' => out[ZONE_NAME] = if len >= 4 { 6 } else { 5 },
            _ => {}
        }
    }
    out
}

/// The values that a locale supports for an extension key, the default first.
fn key_data(h: &dyn data::LocaleData, locale: &str, key: &str) -> Vec<String> {
    let info = h.locale_info(locale).unwrap_or_else(LocaleInfo::root);
    let mut list = match key {
        "ca" => {
            // The calendars of the engine. The host gives the order of preference.
            let mut list: Vec<String> = info.calendars.into_iter().filter(|c| Calendar::from_id(c).is_some_and(|k| k.id() == c)).collect();
            list.push("gregory".to_string());
            list.extend(temporal::calendar_ids().map(String::from));
            list
        }
        "hc" => {
            let mut list = info.hour_cycles;
            list.extend(HOUR_CYCLES.map(|(name, _)| name.to_string()));
            list
        }
        _ => return numberformat::nu_key_data(h, locale, key),
    };
    let mut seen = Vec::new();
    list.retain(|v| {
        let new = !seen.contains(v);
        seen.push(v.clone());
        new
    });
    list
}

/// The fields of the options for one kind of value (GetDateTimeFormat). `None` when the options have fields and none
/// of them is a field of the kind.
fn select(options: &Components, required: Required, defaults: Defaults, inherit_all: bool) -> Option<Components> {
    let date = [WEEKDAY, YEAR, MONTH, DAY];
    let time = [DAY_PERIOD, HOUR, MINUTE, SECOND, FRACTION];
    let required_options: Vec<usize> = match required {
        Required::Date => date.to_vec(),
        Required::Time => time.to_vec(),
        Required::YearMonth => vec![YEAR, MONTH],
        Required::MonthDay => vec![MONTH, DAY],
        Required::Any => date.iter().chain(&time).copied().collect(),
    };
    let default_options: &[usize] = match defaults {
        Defaults::Date => &[YEAR, MONTH, DAY],
        Defaults::Time => &[HOUR, MINUTE, SECOND],
        Defaults::YearMonth => &[YEAR, MONTH],
        Defaults::MonthDay => &[MONTH, DAY],
        Defaults::All | Defaults::Zoned => &[YEAR, MONTH, DAY, HOUR, MINUTE, SECOND],
    };
    let mut out = if inherit_all { *options } else { [0; 11] };
    if !inherit_all && matches!(required, Required::Date | Required::YearMonth | Required::Any) {
        out[ERA] = options[ERA];
    }
    let any_present = date.iter().chain(&time).any(|i| options[*i] != 0);
    let mut need_defaults = true;
    for i in required_options {
        if options[i] != 0 {
            out[i] = options[i];
            need_defaults = false;
        }
    }
    if need_defaults {
        if any_present && !inherit_all {
            return None;
        }
        for i in default_options {
            out[*i] = 2;
        }
        if defaults == Defaults::Zoned && out[ZONE_NAME] == 0 {
            out[ZONE_NAME] = 1;
        }
    }
    Some(out)
}

impl DateTimeFormat {
    /// The object before the constructor reads the options.
    fn placeholder() -> DateTimeFormat {
        let data = Rc::new(root::data(Calendar::Gregory));
        DateTimeFormat {
            locale: String::new(),
            data_locale: String::new(),
            cal: Calendar::Gregory,
            numbering_system: String::new(),
            digits: ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'],
            tz: TimeZone::Utc,
            hour_letter: 'H',
            date_style: None,
            time_style: None,
            formats: Default::default(),
            generator: Generator::new(&data, "."),
            data,
        }
    }

    /// Give the hour fields of a pattern the letter of the hour cycle.
    fn fix_hours(&self, mut tokens: Vec<Token>) -> Vec<Token> {
        for t in tokens.iter_mut() {
            if let Token::Field(letter @ ('h' | 'H' | 'K' | 'k'), _) = t {
                *letter = self.hour_letter;
            }
        }
        tokens
    }

    /// The pattern for component options.
    fn pattern_for(&self, c: &Components) -> Vec<Token> {
        let mut skeleton = Skeleton::default();
        for (i, value) in c.iter().enumerate() {
            if *value != 0 {
                let (letter, len) = component_field(i, *value, self.hour_letter);
                skeleton.set(letter, len);
            }
        }
        skeleton.fix_day_period();
        self.fix_hours(self.generator.best_pattern(&skeleton))
    }

    /// The pattern of a style with only the fields of `keep` (AdjustDateTimeStyleFormat).
    fn restrict(&self, tokens: &[Token], keep: &[usize]) -> Vec<Token> {
        let mut skeleton = Skeleton::of(tokens);
        let mut changed = false;
        for field in 0..16 {
            if skeleton.has(field) && !keep.contains(&field) {
                skeleton.clear(field);
                changed = true;
            }
        }
        if !changed {
            return tokens.to_vec();
        }
        self.fix_hours(self.generator.best_pattern(&skeleton))
    }

    /// The pattern of a time style with the hour cycle of the object.
    fn time_style_pattern(&self, style: usize) -> Vec<Token> {
        let tokens = pattern::parse(&self.data.time_formats[style]);
        let half = |letter: char| matches!(letter, 'h' | 'K');
        let own = tokens.iter().find_map(|t| match t {
            Token::Field(letter @ ('h' | 'H' | 'K' | 'k'), _) => Some(*letter),
            _ => None,
        });
        match own {
            Some(letter) if half(letter) != half(self.hour_letter) => {
                // The other kind of hour cycle needs a different pattern: with or without the day period.
                let mut skeleton = Skeleton::default();
                for t in &tokens {
                    match t {
                        Token::Field('a' | 'b' | 'B', _) | Token::Literal(_) => {}
                        Token::Field('h' | 'H' | 'K' | 'k', len) => skeleton.set(self.hour_letter, *len),
                        Token::Field(letter, len) => skeleton.set(*letter, *len),
                    }
                }
                skeleton.fix_day_period();
                self.fix_hours(self.generator.best_pattern(&skeleton))
            }
            _ => self.fix_hours(tokens),
        }
    }

    fn set_style_formats(&mut self) {
        use pattern::{DAY as D, DAY_PERIOD as P, ERA as G, FRACTION as F, HOUR as H, MINUTE as MI, MONTH as M, SECOND as S, YEAR as Y};
        let date = self.date_style.map(|s| pattern::parse(&self.data.date_formats[s]));
        let time = self.time_style.map(|s| self.time_style_pattern(s));
        let glue = |date: &[Token], time: &[Token]| {
            let format = &self.data.date_time_style_formats[self.date_style.unwrap_or(3)];
            pattern::join(if format.is_empty() { "{1}, {0}" } else { format }, time, date)
        };
        let plain_time = time.as_ref().map(|t| self.restrict(t, &[P, H, MI, S, F]));
        let both = |date: &Option<Vec<Token>>, time: &Option<Vec<Token>>| match (date, time) {
            (Some(d), Some(t)) => Some(glue(d, t)),
            (Some(one), None) | (None, Some(one)) => Some(one.clone()),
            (None, None) => None,
        };
        self.formats = [
            both(&date, &time),
            date.clone(),
            date.as_ref().map(|d| self.restrict(d, &[G, Y, M])),
            date.as_ref().map(|d| self.restrict(d, &[M, D])),
            plain_time.clone(),
            both(&date, &plain_time),
            both(&date, &time),
        ];
    }

    fn set_component_formats(&mut self, options: &Components, required: Required, defaults: Defaults) {
        let instant_defaults = if defaults == Defaults::Zoned { Defaults::Zoned } else { Defaults::All };
        let kinds = [
            select(options, required, defaults, true),
            select(options, Required::Date, Defaults::Date, false),
            select(options, Required::YearMonth, Defaults::YearMonth, false),
            select(options, Required::MonthDay, Defaults::MonthDay, false),
            select(options, Required::Time, Defaults::Time, false),
            select(options, Required::Any, Defaults::All, false),
            select(options, Required::Any, instant_defaults, true),
        ];
        self.formats = kinds.map(|c| c.map(|c| self.pattern_for(&c)));
    }
}

/// CreateDateTimeFormat, without the object. `zone` is the time zone of a `Temporal.ZonedDateTime` for its `toLocaleString`.
fn create_format(vm: &mut Vm, locales: Value, options: Value, required: Required, defaults: Defaults, zone: Option<TimeZone>) -> JsResult<DateTimeFormat> {
    let requested = canonicalize_locale_list(vm, locales)?;
    let options = coerce_options(vm, options)?;
    locale_matcher_option(vm, options)?;
    let calendar = string_option(vm, options, "calendar", &[])?;
    if calendar.as_deref().is_some_and(|c| !tag::is_type(c)) {
        return vm.range_err("The calendar option is not a valid type");
    }
    let numbering = string_option(vm, options, "numberingSystem", &[])?;
    if numbering.as_deref().is_some_and(|n| !tag::is_type(n)) {
        return vm.range_err("The numberingSystem option is not a valid type");
    }
    let hour12 = bool_option(vm, options, "hour12")?;
    let hour_cycle = string_option(vm, options, "hourCycle", &HOUR_CYCLES.map(|(name, _)| name))?;
    // The option `hour12` replaces the option `hourCycle` and the keyword `hc` of the locale.
    let relevant: &[&'static str] = if hour12.is_some() { &["ca", "nu"] } else { &["ca", "hc", "nu"] };
    let r = resolve_locale(vm, &requested, relevant, &[("ca", calendar), ("hc", hour_cycle), ("nu", numbering)], &key_data);
    let info = host(vm).locale_info(&r.data_locale).unwrap_or_else(LocaleInfo::root);
    let preferred = |half: bool| info.hour_cycles.iter().find(|c| matches!(c.as_str(), "h11" | "h12") == half).cloned();
    let hour_cycle = match hour12 {
        Some(true) => preferred(true).unwrap_or_else(|| "h12".into()),
        Some(false) => preferred(false).unwrap_or_else(|| "h23".into()),
        None => r.get("hc").to_string(),
    };
    let hour_letter = HOUR_CYCLES.iter().find(|(name, _)| *name == hour_cycle).map_or('H', |(_, letter)| *letter);

    let zone_option = getp(vm, options, "timeZone")?;
    let tz = match zone {
        Some(_) if !zone_option.is_undefined() => return vm.type_err("The timeZone option is not permitted: the value has a time zone"),
        Some(tz) => tz,
        None if zone_option.is_undefined() => temporal::system_time_zone(vm)?,
        None => {
            let id = vm.to_rust_string(zone_option)?;
            temporal::time_zone_from_identifier(vm, &id)?
        }
    };

    let mut components: Components = [0; 11];
    let mut explicit = false;
    for (i, (name, values)) in COMPONENTS.iter().enumerate() {
        let value = if i == FRACTION {
            number_option(vm, options, name, 1.0, 3.0, None)?.map(|n| n as u8)
        } else {
            string_option(vm, options, name, values)?.and_then(|v| values.iter().position(|x| *x == v)).map(|p| p as u8 + 1)
        };
        if let Some(v) = value {
            components[i] = v;
            explicit = true;
        }
    }
    string_option(vm, options, "formatMatcher", &["basic", "best fit"])?;
    let style = |vm: &mut Vm, name: &str| -> JsResult<Option<usize>> { Ok(string_option(vm, options, name, &STYLES)?.and_then(|v| STYLES.iter().position(|x| *x == v))) };
    let date_style = style(vm, "dateStyle")?;
    let time_style = style(vm, "timeStyle")?;
    if date_style.is_some() || time_style.is_some() {
        if explicit {
            return vm.type_err("dateStyle and timeStyle cannot be used with other date and time options");
        }
        let date_only = matches!(required, Required::Date | Required::YearMonth | Required::MonthDay);
        if (date_only && time_style.is_some()) || (required == Required::Time && date_style.is_some()) {
            return vm.type_err("The style option is not permitted for this kind of value");
        }
    }

    let cal = Calendar::from_id(r.get("ca")).unwrap_or(Calendar::Gregory);
    let data_calendar = if cal.is_iso() { "gregory" } else { cal.id() };
    let numbering_system = r.get("nu").to_string();
    let data = Rc::new(host(vm).date_time(&r.data_locale, data_calendar).unwrap_or_else(|| root::data(cal)));
    let decimal = host(vm).numbers(&r.data_locale, &numbering_system).map_or_else(|| ".".to_string(), |n| n.decimal);
    let mut f = DateTimeFormat {
        digits: numberformat::digit_chars(&numbering_system).unwrap_or(['0', '1', '2', '3', '4', '5', '6', '7', '8', '9']),
        locale: r.locale,
        data_locale: r.data_locale,
        cal,
        numbering_system,
        tz,
        hour_letter,
        date_style,
        time_style,
        formats: Default::default(),
        generator: Generator::new(&data, &decimal),
        data,
    };
    if date_style.is_some() || time_style.is_some() {
        f.set_style_formats();
    } else {
        f.set_component_formats(&components, required, defaults);
    }
    Ok(f)
}

fn slot(vm: &Vm, v: Value) -> Option<Rc<DateTimeFormat>> {
    match intl_data(vm, v) {
        Some(IntlData::DateTimeFormat(f)) => Some((**f).clone()),
        _ => None,
    }
}

fn this_format(vm: &mut Vm, this: Value, method: &str) -> JsResult<Rc<DateTimeFormat>> {
    match slot(vm, this) {
        Some(f) => Ok(f),
        None => vm.type_err(&format!("Intl.DateTimeFormat.prototype.{method} called on an object that is not an Intl.DateTimeFormat")),
    }
}

/// UnwrapDateTimeFormat: an object that the constructor made without `new` holds the format in a symbol property.
fn unwrap(vm: &mut Vm, this: Value, method: &str) -> JsResult<(Value, Rc<DateTimeFormat>)> {
    if let Some(f) = slot(vm, this) {
        return Ok((this, f));
    }
    if this.is_object() {
        let ctor = Value::obj(vm.realm.intrinsics[CTOR]);
        if vm.ordinary_has_instance(ctor, this)? {
            let sym = fallback_symbol(vm);
            let inner = vm.get_v(this, PropKey::Symbol(sym))?;
            if let Some(f) = slot(vm, inner) {
                return Ok((inner, f));
            }
        }
    }
    this_format(vm, this, method).map(|f| (this, f))
}

fn ctor(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let nt = vm.new_target;
    let obj = create(vm, nt, PROTO, IntlData::DateTimeFormat(Box::new(Rc::new(DateTimeFormat::placeholder()))))?;
    let format = create_format(vm, arg(args, 0), arg(args, 1), Required::Any, Defaults::Date, None)?;
    if let Some(o) = intl_object_mut(vm, obj) {
        o.data = IntlData::DateTimeFormat(Box::new(Rc::new(format)));
    }
    // The legacy mode (ChainDateTimeFormat): a call without `new` on an object that inherits from the prototype
    // stores the new object in that object, under %IntlLegacyConstructedSymbol%.
    if nt.is_undefined() && this.is_object() {
        let active = Value::obj(vm.realm.intrinsics[CTOR]);
        if vm.ordinary_has_instance(active, this)? {
            if let (sym, Some(target)) = (fallback_symbol(vm), this.as_obj()) {
                let desc = crate::ops::PropDesc { value: Some(obj), writable: Some(false), enumerable: Some(false), configurable: Some(false), ..Default::default() };
                vm.define_or_throw(target, PropKey::Symbol(sym), &desc)?;
                return Ok(this);
            }
        }
    }
    Ok(obj)
}

fn resolved_options(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (_, f) = unwrap(vm, this, "resolvedOptions")?;
    let o = vm.new_object();
    set_str(vm, o, "locale", &f.locale);
    set_str(vm, o, "calendar", f.cal.id());
    set_str(vm, o, "numberingSystem", &f.numbering_system);
    let zone = f.tz.id(&vm.zones);
    set_str(vm, o, "timeZone", &zone);
    let best = f.formats[BEST].as_deref().unwrap_or(&[]);
    let components = components_of(best);
    if components[HOUR] != 0 {
        let name = HOUR_CYCLES.iter().find(|(_, letter)| *letter == f.hour_letter).map_or("h23", |(name, _)| name);
        set_str(vm, o, "hourCycle", name);
        set_prop(vm, o, "hour12", Value::bool(matches!(f.hour_letter, 'h' | 'K')));
    }
    if f.date_style.is_none() && f.time_style.is_none() {
        for (i, (name, values)) in COMPONENTS.iter().enumerate() {
            match components[i] {
                0 => {}
                v if i == FRACTION => set_prop(vm, o, name, Value::num(v as f64)),
                v => set_str(vm, o, name, values[v as usize - 1]),
            }
        }
    }
    if let Some(s) = f.date_style {
        set_str(vm, o, "dateStyle", STYLES[s]);
    }
    if let Some(s) = f.time_style {
        set_str(vm, o, "timeStyle", STYLES[s]);
    }
    Ok(Value::obj(o))
}

// ---- Values ----

/// A value that a format can show: a time value of `Date`, or the slots of a Temporal object.
#[derive(Clone, Copy)]
enum Formattable {
    Number(f64),
    Temporal(TemporalData),
}

/// ToDateTimeFormattable.
fn to_formattable(vm: &mut Vm, v: Value) -> JsResult<Formattable> {
    match temporal::tdata(vm, v) {
        Some(TemporalData::Duration(_)) | None => Ok(Formattable::Number(vm.to_number(v)?)),
        Some(d) => Ok(Formattable::Temporal(d)),
    }
}

fn ranged<T>(vm: &mut Vm, r: Result<T, &'static str>) -> JsResult<T> {
    match r {
        Ok(v) => Ok(v),
        Err(m) => vm.range_err(m),
    }
}

impl DateTimeFormat {
    /// The fields of an instant in the time zone of the format.
    fn instant_fields(&self, vm: &mut Vm, ns: i128) -> JsResult<Fields> {
        let offset = self.tz.offset_ns(&vm.zones, ns);
        let (date, time) = temporal::datetime_from_epoch_ns(ns + offset);
        let mut x = ranged(vm, fields::fields(self.cal, date, time))?;
        x.epoch_seconds = ns.div_euclid(1_000_000_000) as i64;
        x.offset_seconds = offset.div_euclid(1_000_000_000) as i64;
        Ok(x)
    }

    /// HandleDateTimeValue: the kind of the format and the fields of a value.
    fn handle(&self, vm: &mut Vm, value: Formattable) -> JsResult<(usize, Fields)> {
        let epoch = IsoDate::new(1970, 1, 1);
        // A date with a calendar: the calendar must be the calendar of the format. `any_iso` permits the ISO 8601 calendar.
        let check = |vm: &mut Vm, cal: Calendar, any_iso: bool| -> JsResult<()> {
            if cal != self.cal && !(any_iso && cal.is_iso()) {
                return vm.range_err("The calendar of the value is not the calendar of the format");
            }
            Ok(())
        };
        let (kind, x) = match value {
            Formattable::Number(t) => {
                if !t.is_finite() || t.abs() > 8.64e15 {
                    return vm.range_err("Invalid time value");
                }
                (BEST, self.instant_fields(vm, t.trunc() as i128 * 1_000_000)?)
            }
            Formattable::Temporal(TemporalData::Instant(ns)) => (INSTANT, self.instant_fields(vm, ns)?),
            Formattable::Temporal(TemporalData::Date(d, cal)) => {
                check(vm, cal, true)?;
                (PLAIN_DATE, ranged(vm, fields::fields(self.cal, d, Time::default()))?)
            }
            Formattable::Temporal(TemporalData::DateTime(d, t, cal)) => {
                check(vm, cal, true)?;
                (PLAIN_DATE_TIME, ranged(vm, fields::fields(self.cal, d, t))?)
            }
            Formattable::Temporal(TemporalData::YearMonth(d, cal)) => {
                check(vm, cal, false)?;
                (YEAR_MONTH, ranged(vm, fields::fields(self.cal, d, Time::default()))?)
            }
            Formattable::Temporal(TemporalData::MonthDay(d, cal)) => {
                check(vm, cal, false)?;
                (MONTH_DAY, ranged(vm, fields::fields(self.cal, d, Time::default()))?)
            }
            Formattable::Temporal(TemporalData::Time(t)) => (PLAIN_TIME, ranged(vm, fields::fields(self.cal, epoch, t))?),
            Formattable::Temporal(_) => return vm.type_err("Intl.DateTimeFormat cannot format a Temporal.ZonedDateTime. Use its toLocaleString method"),
        };
        if self.formats[kind].is_none() {
            return vm.type_err("The options of the format have no field for this kind of value");
        }
        Ok((kind, x))
    }

    fn format_value(&self, vm: &mut Vm, value: Formattable) -> JsResult<Vec<(&'static str, String)>> {
        let (kind, x) = self.handle(vm, value)?;
        Ok(self.parts(vm, self.formats[kind].as_deref().unwrap_or(&[]), &x))
    }
}

/// The value of the argument of `format` and `formatToParts`: `undefined` is the time now.
fn date_argument(vm: &mut Vm, v: Value) -> JsResult<Formattable> {
    if v.is_undefined() {
        return Ok(Formattable::Number((vm.zones.clock.now().div_euclid(1_000_000)) as f64));
    }
    to_formattable(vm, v)
}

fn text_of(parts: &[(&'static str, String)]) -> String {
    parts.iter().map(|(_, text)| text.as_str()).collect()
}

/// The function that the `format` getter returns. It holds the format object.
fn bound_format(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let data = vm.callee_data();
    let f = this_format(vm, data.first().copied().unwrap_or(Value::UNDEFINED), "format")?;
    let x = date_argument(vm, arg(args, 0))?;
    let parts = f.format_value(vm, x)?;
    Ok(vm.str(&text_of(&parts)))
}

fn format_getter(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let (obj, _) = unwrap(vm, this, "format")?;
    if let Some(f) = intl_object_mut(vm, obj).and_then(|o| o.values.first().copied()) {
        return Ok(f);
    }
    let f = vm.make_native_closure("", 1, bound_format, vec![obj]);
    if let Some(o) = intl_object_mut(vm, obj) {
        o.values.push(f);
    }
    Ok(f)
}

fn format_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let f = this_format(vm, this, "formatToParts")?;
    let x = date_argument(vm, arg(args, 0))?;
    let parts = f.format_value(vm, x)?;
    Ok(parts_array(vm, &parts, &[]))
}

/// The parts of a range, each with its source.
fn range_parts(vm: &mut Vm, this: Value, args: &[Value], method: &str) -> JsResult<Vec<(&'static str, String, &'static str)>> {
    let f = this_format(vm, this, method)?;
    let (start, end) = (arg(args, 0), arg(args, 1));
    if start.is_undefined() || end.is_undefined() {
        return vm.type_err("A range needs a start and an end");
    }
    let x = to_formattable(vm, start)?;
    let y = to_formattable(vm, end)?;
    let same_kind = match (x, y) {
        (Formattable::Number(_), Formattable::Number(_)) => true,
        (Formattable::Temporal(a), Formattable::Temporal(b)) => std::mem::discriminant(&a) == std::mem::discriminant(&b),
        _ => false,
    };
    if !same_kind {
        return vm.type_err("The start and the end of a range must be values of the same kind");
    }
    let (kind, a) = f.handle(vm, x)?;
    let (_, b) = f.handle(vm, y)?;
    Ok(f.range(vm, f.formats[kind].as_deref().unwrap_or(&[]), &a, &b))
}

fn format_range(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let parts = range_parts(vm, this, args, "formatRange")?;
    let text: String = parts.iter().map(|(_, text, _)| text.as_str()).collect();
    Ok(vm.str(&text))
}

fn format_range_to_parts(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let parts = range_parts(vm, this, args, "formatRangeToParts")?;
    let mut out = Vec::new();
    for (ty, value, source) in parts {
        let o = vm.new_object();
        set_str(vm, o, "type", ty);
        set_str(vm, o, "value", &value);
        set_str(vm, o, "source", source);
        out.push(Value::obj(o));
    }
    Ok(Value::obj(vm.new_array(out)))
}

// ---- toLocaleString ----

/// `Date.prototype.toLocaleString` (`kind` 0), `toLocaleDateString` (1), and `toLocaleTimeString` (2) for a time value.
pub(crate) fn date_to_locale_string(vm: &mut Vm, t: f64, args: &[Value], kind: u8) -> JsResult<Value> {
    let (required, defaults) = match kind {
        1 => (Required::Date, Defaults::Date),
        2 => (Required::Time, Defaults::Time),
        _ => (Required::Any, Defaults::All),
    };
    let f = create_format(vm, arg(args, 0), arg(args, 1), required, defaults, None)?;
    if t.is_nan() {
        return Ok(vm.str("Invalid Date"));
    }
    let parts = f.format_value(vm, Formattable::Number(t))?;
    Ok(vm.str(&text_of(&parts)))
}

/// `toLocaleString` of the Temporal types. `K` is the type: 0 Instant, 1 PlainDate, 2 PlainTime, 3 PlainDateTime,
/// 4 PlainYearMonth, 5 PlainMonthDay, 6 ZonedDateTime.
pub(crate) fn temporal_to_locale_string<const K: u8>(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    let data = temporal::tdata(vm, this);
    let (required, defaults, zone) = match (K, data) {
        (0, Some(TemporalData::Instant(_))) => (Required::Any, Defaults::All, None),
        (1, Some(TemporalData::Date(..))) => (Required::Date, Defaults::Date, None),
        (2, Some(TemporalData::Time(_))) => (Required::Time, Defaults::Time, None),
        (3, Some(TemporalData::DateTime(..))) => (Required::Any, Defaults::All, None),
        (4, Some(TemporalData::YearMonth(..))) => (Required::YearMonth, Defaults::YearMonth, None),
        (5, Some(TemporalData::MonthDay(..))) => (Required::MonthDay, Defaults::MonthDay, None),
        (6, Some(TemporalData::Zoned(_, tz, _))) => (Required::Any, Defaults::Zoned, Some(tz)),
        _ => return vm.type_err("toLocaleString called on an object that is not a Temporal object of this type"),
    };
    let f = create_format(vm, arg(args, 0), arg(args, 1), required, defaults, zone)?;
    let value = match data {
        Some(TemporalData::Zoned(ns, _, cal)) => {
            if !cal.is_iso() && cal != f.cal {
                return vm.range_err("The calendar of the value is not the calendar of the format");
            }
            TemporalData::Instant(ns)
        }
        Some(d) => d,
        None => unreachable!(),
    };
    let parts = f.format_value(vm, Formattable::Temporal(value))?;
    Ok(vm.str(&text_of(&parts)))
}

pub fn install(vm: &mut Vm, intl: ObjId) {
    let (c, proto) = class(vm, intl, "DateTimeFormat", 0, ctor, PROTO);
    vm.realm.intrinsics.insert(CTOR, c);
    vm.method(c, "supportedLocalesOf", 1, supported_locales_of);
    vm.method(proto, "resolvedOptions", 0, resolved_options);
    vm.getter(proto, "format", format_getter);
    vm.method(proto, "formatToParts", 1, format_to_parts);
    vm.method(proto, "formatRange", 2, format_range);
    vm.method(proto, "formatRangeToParts", 2, format_range_to_parts);
}
