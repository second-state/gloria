//! Temporal units and rounding. All arithmetic is exact: the values are `i128`.

use std::cmp::Ordering;

/// A Temporal unit. A larger unit has a smaller number.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Unit {
    Year,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
    Millisecond,
    Microsecond,
    Nanosecond,
}

pub const UNITS: [Unit; 10] =
    [Unit::Year, Unit::Month, Unit::Week, Unit::Day, Unit::Hour, Unit::Minute, Unit::Second, Unit::Millisecond, Unit::Microsecond, Unit::Nanosecond];

impl Unit {
    /// The length in nanoseconds. Only for the day and the time units.
    pub fn ns(self) -> i128 {
        match self {
            Unit::Day => 86_400_000_000_000,
            Unit::Hour => 3_600_000_000_000,
            Unit::Minute => 60_000_000_000,
            Unit::Second => 1_000_000_000,
            Unit::Millisecond => 1_000_000,
            Unit::Microsecond => 1_000,
            Unit::Nanosecond => 1,
            _ => unreachable!("a calendar unit has no fixed length"),
        }
    }
    /// IsCalendarUnit.
    pub fn is_calendar(self) -> bool {
        self <= Unit::Week
    }
    /// TemporalUnitCategory is date.
    pub fn is_date(self) -> bool {
        self <= Unit::Day
    }
    /// LargerOfTwoTemporalUnits.
    pub fn larger(self, other: Unit) -> Unit {
        self.min(other)
    }
    /// The singular or the plural name.
    pub fn parse(s: &str) -> Option<Unit> {
        Some(match s {
            "year" | "years" => Unit::Year,
            "month" | "months" => Unit::Month,
            "week" | "weeks" => Unit::Week,
            "day" | "days" => Unit::Day,
            "hour" | "hours" => Unit::Hour,
            "minute" | "minutes" => Unit::Minute,
            "second" | "seconds" => Unit::Second,
            "millisecond" | "milliseconds" => Unit::Millisecond,
            "microsecond" | "microseconds" => Unit::Microsecond,
            "nanosecond" | "nanoseconds" => Unit::Nanosecond,
            _ => return None,
        })
    }
    /// MaximumTemporalDurationRoundingIncrement.
    pub fn max_increment(self) -> Option<i128> {
        match self {
            Unit::Hour => Some(24),
            Unit::Minute | Unit::Second => Some(60),
            Unit::Millisecond | Unit::Microsecond | Unit::Nanosecond => Some(1000),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Ceil,
    Floor,
    Expand,
    Trunc,
    HalfCeil,
    HalfFloor,
    HalfExpand,
    HalfTrunc,
    HalfEven,
}

pub const MODE_NAMES: [&str; 9] = ["ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfExpand", "halfTrunc", "halfEven"];
pub const MODES: [Mode; 9] =
    [Mode::Ceil, Mode::Floor, Mode::Expand, Mode::Trunc, Mode::HalfCeil, Mode::HalfFloor, Mode::HalfExpand, Mode::HalfTrunc, Mode::HalfEven];

impl Mode {
    /// NegateRoundingMode.
    pub fn negate(self) -> Mode {
        match self {
            Mode::Ceil => Mode::Floor,
            Mode::Floor => Mode::Ceil,
            Mode::HalfCeil => Mode::HalfFloor,
            Mode::HalfFloor => Mode::HalfCeil,
            m => m,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UMode {
    Zero,
    Infinity,
    HalfZero,
    HalfInfinity,
    HalfEven,
}

/// GetUnsignedRoundingMode.
pub fn unsigned_mode(mode: Mode, negative: bool) -> UMode {
    match (mode, negative) {
        (Mode::Ceil, false) | (Mode::Floor, true) | (Mode::Expand, _) => UMode::Infinity,
        (Mode::Ceil, true) | (Mode::Floor, false) | (Mode::Trunc, _) => UMode::Zero,
        (Mode::HalfCeil, false) | (Mode::HalfFloor, true) | (Mode::HalfExpand, _) => UMode::HalfInfinity,
        (Mode::HalfCeil, true) | (Mode::HalfFloor, false) | (Mode::HalfTrunc, _) => UMode::HalfZero,
        (Mode::HalfEven, _) => UMode::HalfEven,
    }
}

/// ApplyUnsignedRoundingMode. The value is between `r1` and `r2`. `exact` says that the value is `r1`.
/// `half` compares the distance to `r1` with the distance to `r2`. The result is true for `r2`.
pub fn pick_r2(mode: UMode, exact: bool, half: Ordering, r1_even: bool) -> bool {
    if exact {
        return false;
    }
    match mode {
        UMode::Zero => false,
        UMode::Infinity => true,
        _ => match half {
            Ordering::Less => false,
            Ordering::Greater => true,
            Ordering::Equal => match mode {
                UMode::HalfZero => false,
                UMode::HalfInfinity => true,
                _ => !r1_even,
            },
        },
    }
}

/// RoundNumberToIncrement. The result is a multiple of `inc`.
pub fn round_to_increment(x: i128, inc: i128, mode: Mode) -> i128 {
    let negative = x < 0;
    let a = x.abs();
    let (q, rem) = (a / inc, a % inc);
    let up = pick_r2(unsigned_mode(mode, negative), rem == 0, (rem * 2).cmp(&inc), q % 2 == 0);
    let r = (q + up as i128) * inc;
    if negative {
        -r
    } else {
        r
    }
}

/// RoundNumberToIncrementAsIfPositive.
pub fn round_as_if_positive(x: i128, inc: i128, mode: Mode) -> i128 {
    let (q, rem) = (x.div_euclid(inc), x.rem_euclid(inc));
    let up = pick_r2(unsigned_mode(mode, false), rem == 0, (rem * 2).cmp(&inc), q.rem_euclid(2) == 0);
    (q + up as i128) * inc
}

/// The Number that is nearest to the fraction `n / d`. `d` is not zero.
pub fn ratio_to_f64(n: i128, d: i128) -> f64 {
    if n == 0 {
        return 0.0;
    }
    let negative = (n < 0) != (d < 0);
    let (n, d) = (n.unsigned_abs(), d.unsigned_abs());
    let (mut q, mut r) = (n / d, n % d);
    let mut shift = 0;
    // Make 64 significant bits. The lowest bit then records that a remainder is left.
    while q < (1u128 << 64) && r != 0 && shift < 300 {
        r <<= 1;
        q <<= 1;
        if r >= d {
            r -= d;
            q |= 1;
        }
        shift += 1;
    }
    if r != 0 {
        q |= 1;
    }
    let f = (q as f64) * 2f64.powi(-shift);
    if negative {
        -f
    } else {
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding() {
        assert_eq!(round_to_increment(25, 10, Mode::HalfExpand), 30);
        assert_eq!(round_to_increment(-25, 10, Mode::HalfExpand), -30);
        assert_eq!(round_to_increment(-25, 10, Mode::HalfCeil), -20);
        assert_eq!(round_to_increment(25, 10, Mode::HalfEven), 20);
        assert_eq!(round_to_increment(35, 10, Mode::HalfEven), 40);
        assert_eq!(round_to_increment(-21, 10, Mode::Floor), -30);
        assert_eq!(round_as_if_positive(-25, 10, Mode::HalfExpand), -20);
        assert_eq!(round_as_if_positive(-21, 10, Mode::Trunc), -30);
    }

    #[test]
    fn ratio() {
        assert_eq!(ratio_to_f64(1, 3), 1.0 / 3.0);
        assert_eq!(ratio_to_f64(-7, 2), -3.5);
        assert_eq!(ratio_to_f64(9_007_199_254_740_993, 1), 9007199254740992.0);
        assert_eq!(ratio_to_f64(1, 1_000_000_000), 1e-9);
    }
}
