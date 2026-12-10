//! The options of the Temporal methods. Each function reads its property one time, in the order of the specification.

use super::calendar::{Digits, ShowCalendar};
use super::round::*;
use super::timezone::{Disambiguation, OffsetOption};
use super::getp;
use crate::interp::{JsResult, Vm};
use crate::value::Value;

/// An options argument.
#[derive(Clone, Copy)]
pub enum Opts {
    /// `undefined`: each option has its default.
    None,
    Obj(Value),
    /// A string argument of `round` or `total`: one option with this name and value.
    Single(&'static str, Value),
}

impl Opts {
    pub fn get(self, vm: &mut Vm, name: &str) -> JsResult<Value> {
        match self {
            Opts::None => Ok(Value::UNDEFINED),
            Opts::Obj(o) => getp(vm, o, name),
            Opts::Single(n, v) => Ok(if n == name { v } else { Value::UNDEFINED }),
        }
    }
}

/// GetOptionsObject.
pub fn options_object(vm: &mut Vm, v: Value) -> JsResult<Opts> {
    if v.is_undefined() {
        Ok(Opts::None)
    } else if v.is_object() {
        Ok(Opts::Obj(v))
    } else {
        vm.type_err("The options must be an object or undefined")
    }
}

/// The argument of `round` and `total`: a string is the value of the option `key`.
pub fn round_to_param(vm: &mut Vm, v: Value, key: &'static str) -> JsResult<Opts> {
    if v.is_undefined() {
        return vm.type_err("The argument is required");
    }
    if v.is_string() {
        return Ok(Opts::Single(key, v));
    }
    options_object(vm, v)
}

/// GetOption for a string. `None` when the property is `undefined`.
pub fn string_option(vm: &mut Vm, opts: Opts, name: &str) -> JsResult<Option<String>> {
    let v = opts.get(vm, name)?;
    if v.is_undefined() {
        return Ok(None);
    }
    Ok(Some(vm.to_rust_string(v)?))
}

/// GetOption with a list of permitted values. The result is the index of the value.
pub fn choice(vm: &mut Vm, opts: Opts, name: &str, values: &[&str], default: usize) -> JsResult<usize> {
    match string_option(vm, opts, name)? {
        None => Ok(default),
        Some(s) => match values.iter().position(|v| *v == s) {
            Some(i) => Ok(i),
            None => vm.range_err(&format!("The value {s} is not correct for the option {name}")),
        },
    }
}

/// GetTemporalOverflowOption. True for `reject`.
pub fn overflow_reject(vm: &mut Vm, opts: Opts) -> JsResult<bool> {
    Ok(choice(vm, opts, "overflow", &["constrain", "reject"], 0)? == 1)
}

/// GetTemporalDisambiguationOption.
pub fn disambiguation(vm: &mut Vm, opts: Opts) -> JsResult<Disambiguation> {
    let all = [Disambiguation::Compatible, Disambiguation::Earlier, Disambiguation::Later, Disambiguation::Reject];
    Ok(all[choice(vm, opts, "disambiguation", &["compatible", "earlier", "later", "reject"], 0)?])
}

/// GetTemporalOffsetOption.
pub fn offset_option(vm: &mut Vm, opts: Opts, fallback: OffsetOption) -> JsResult<OffsetOption> {
    let all = [OffsetOption::Prefer, OffsetOption::Use, OffsetOption::Ignore, OffsetOption::Reject];
    let default = all.iter().position(|o| *o == fallback).unwrap_or(0);
    Ok(all[choice(vm, opts, "offset", &["prefer", "use", "ignore", "reject"], default)?])
}

/// GetTemporalShowCalendarNameOption.
pub fn show_calendar(vm: &mut Vm, opts: Opts) -> JsResult<ShowCalendar> {
    let all = [ShowCalendar::Auto, ShowCalendar::Always, ShowCalendar::Never, ShowCalendar::Critical];
    Ok(all[choice(vm, opts, "calendarName", &["auto", "always", "never", "critical"], 0)?])
}

/// GetRoundingModeOption.
pub fn rounding_mode(vm: &mut Vm, opts: Opts, fallback: Mode) -> JsResult<Mode> {
    let default = MODES.iter().position(|m| *m == fallback).unwrap_or(0);
    Ok(MODES[choice(vm, opts, "roundingMode", &MODE_NAMES, default)?])
}

/// ToIntegerWithTruncation.
pub fn to_int_trunc(vm: &mut Vm, v: Value) -> JsResult<f64> {
    let n = vm.to_number(v)?;
    if !n.is_finite() {
        return vm.range_err("The number must be finite");
    }
    Ok(n.trunc() + 0.0)
}

/// ToPositiveIntegerWithTruncation.
pub fn to_pos_int_trunc(vm: &mut Vm, v: Value) -> JsResult<f64> {
    let n = to_int_trunc(vm, v)?;
    if n <= 0.0 {
        return vm.range_err("The number must be positive");
    }
    Ok(n)
}

/// ToIntegerIfIntegral.
pub fn to_int_if_integral(vm: &mut Vm, v: Value) -> JsResult<f64> {
    let n = vm.to_number(v)?;
    if !n.is_finite() || n.fract() != 0.0 {
        return vm.range_err("The number must be an integer");
    }
    Ok(n + 0.0)
}

/// GetRoundingIncrementOption.
pub fn rounding_increment(vm: &mut Vm, opts: Opts) -> JsResult<i128> {
    let v = opts.get(vm, "roundingIncrement")?;
    if v.is_undefined() {
        return Ok(1);
    }
    let n = to_int_trunc(vm, v)?;
    if !(1.0..=1e9).contains(&n) {
        return vm.range_err("The rounding increment must be from 1 to 1000000000");
    }
    Ok(n as i128)
}

/// ValidateTemporalRoundingIncrement.
pub fn validate_increment(vm: &mut Vm, inc: i128, dividend: i128, inclusive: bool) -> JsResult<()> {
    let max = if inclusive || dividend == 1 { dividend } else { dividend - 1 };
    if inc > max || dividend % inc != 0 {
        return vm.range_err("The rounding increment is not correct for the unit");
    }
    Ok(())
}

/// GetTemporalFractionalSecondDigitsOption. `None` is `auto`.
pub fn fractional_digits(vm: &mut Vm, opts: Opts) -> JsResult<Option<u8>> {
    let v = opts.get(vm, "fractionalSecondDigits")?;
    if v.is_undefined() {
        return Ok(None);
    }
    let Some(n) = v.as_num() else {
        if vm.to_rust_string(v)? != "auto" {
            return vm.range_err("fractionalSecondDigits must be 'auto' or a number from 0 to 9");
        }
        return Ok(None);
    };
    if !n.is_finite() || !(0.0..=9.0).contains(&n.floor()) {
        return vm.range_err("fractionalSecondDigits must be 'auto' or a number from 0 to 9");
    }
    Ok(Some(n.floor() as u8))
}

/// The value of a unit option.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UnitOpt {
    Unset,
    Auto,
    Unit(Unit),
}

/// GetTemporalUnitValuedOption.
pub fn unit_option(vm: &mut Vm, opts: Opts, name: &str, required: bool) -> JsResult<UnitOpt> {
    match string_option(vm, opts, name)? {
        None if required => vm.range_err(&format!("The option {name} is required")),
        None => Ok(UnitOpt::Unset),
        Some(s) if s == "auto" => Ok(UnitOpt::Auto),
        Some(s) => match Unit::parse(&s) {
            Some(u) => Ok(UnitOpt::Unit(u)),
            None => vm.range_err(&format!("The value {s} is not a unit")),
        },
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Date,
    Time,
    DateTime,
}

/// ValidateTemporalUnitValue. `auto` and `day` say if these extra values are permitted.
pub fn validate_unit(vm: &mut Vm, u: UnitOpt, group: Group, auto: bool, day: bool) -> JsResult<()> {
    let ok = match u {
        UnitOpt::Unset => true,
        UnitOpt::Auto => auto,
        UnitOpt::Unit(Unit::Day) if day => true,
        UnitOpt::Unit(u) => match group {
            Group::Date => u.is_date(),
            Group::Time => !u.is_date(),
            Group::DateTime => true,
        },
    };
    if !ok {
        return vm.range_err("The unit is not correct for this operation");
    }
    Ok(())
}

pub struct DiffSettings {
    pub smallest: Unit,
    pub largest: Unit,
    pub mode: Mode,
    pub inc: i128,
}

/// GetDifferenceSettings.
pub fn difference_settings(vm: &mut Vm, since: bool, opts: Opts, group: Group, disallowed: &[Unit], fallback_smallest: Unit, smallest_largest_default: Unit) -> JsResult<DiffSettings> {
    let largest = unit_option(vm, opts, "largestUnit", false)?;
    let inc = rounding_increment(vm, opts)?;
    let mut mode = rounding_mode(vm, opts, Mode::Trunc)?;
    let smallest = unit_option(vm, opts, "smallestUnit", false)?;
    validate_unit(vm, largest, group, true, false)?;
    let bad = |vm: &mut Vm| vm.range_err("The unit is not correct for this operation");
    if let UnitOpt::Unit(u) = largest {
        if disallowed.contains(&u) {
            return bad(vm);
        }
    }
    if since {
        mode = mode.negate();
    }
    validate_unit(vm, smallest, group, false, false)?;
    let smallest = match smallest {
        UnitOpt::Unit(u) => u,
        _ => fallback_smallest,
    };
    if disallowed.contains(&smallest) {
        return bad(vm);
    }
    let largest = match largest {
        UnitOpt::Unit(u) => u,
        _ => smallest_largest_default.larger(smallest),
    };
    if largest.larger(smallest) != largest {
        return vm.range_err("The largest unit must not be smaller than the smallest unit");
    }
    if let Some(max) = smallest.max_increment() {
        validate_increment(vm, inc, max, false)?;
    }
    Ok(DiffSettings { smallest, largest, mode, inc })
}

/// The result of ToSecondsStringPrecisionRecord.
pub struct Precision {
    pub digits: Digits,
    pub unit: Unit,
    pub inc: i128,
}

/// ToSecondsStringPrecisionRecord.
pub fn seconds_precision(smallest: UnitOpt, digits: Option<u8>) -> Precision {
    let p = |digits, unit, inc| Precision { digits, unit, inc };
    match smallest {
        UnitOpt::Unit(Unit::Minute) => p(Digits::Minute, Unit::Minute, 1),
        UnitOpt::Unit(Unit::Second) => p(Digits::Fixed(0), Unit::Second, 1),
        UnitOpt::Unit(Unit::Millisecond) => p(Digits::Fixed(3), Unit::Millisecond, 1),
        UnitOpt::Unit(Unit::Microsecond) => p(Digits::Fixed(6), Unit::Microsecond, 1),
        UnitOpt::Unit(Unit::Nanosecond) => p(Digits::Fixed(9), Unit::Nanosecond, 1),
        _ => match digits {
            None => p(Digits::Auto, Unit::Nanosecond, 1),
            Some(0) => p(Digits::Fixed(0), Unit::Second, 1),
            Some(d @ 1..=3) => p(Digits::Fixed(d), Unit::Millisecond, 10i128.pow(3 - d as u32)),
            Some(d @ 4..=6) => p(Digits::Fixed(d), Unit::Microsecond, 10i128.pow(6 - d as u32)),
            Some(d) => p(Digits::Fixed(d), Unit::Nanosecond, 10i128.pow(9 - d as u32)),
        },
    }
}

/// The precision and the rounding mode of a `toString` method with a time.
pub struct ToStringOptions {
    pub precision: Precision,
    pub mode: Mode,
}

/// Check the smallest unit of a `toString` method and find the precision. The caller read the options before.
pub fn to_string_precision(vm: &mut Vm, digits: Option<u8>, mode: Mode, smallest: UnitOpt) -> JsResult<ToStringOptions> {
    validate_unit(vm, smallest, Group::Time, false, false)?;
    if smallest == UnitOpt::Unit(Unit::Hour) {
        return vm.range_err("The smallest unit cannot be the hour");
    }
    Ok(ToStringOptions { precision: seconds_precision(smallest, digits), mode })
}
