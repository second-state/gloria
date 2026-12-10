//! The TZif format (RFC 8536) and the POSIX TZ string of its footer. These functions do not read files.

const SECONDS_PER_DAY: i64 = 86_400;

/// The number of days from 1970-01-01 to the date. The month is from 1 to 12.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The year of a day number.
fn year_of_day(z: i64) -> i64 {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    yoe + era * 400 + (mp >= 10) as i64
}

fn is_leap(y: i64) -> bool {
    y.rem_euclid(4) == 0 && (y.rem_euclid(100) != 0 || y.rem_euclid(400) == 0)
}

/// The date of a change in a POSIX TZ string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RuleDay {
    /// `Jn`: the day of the year from 1 to 365. February 29 is never counted.
    Julian(i64),
    /// `n`: the day of the year from 0 to 365. February 29 is counted.
    ZeroBased(i64),
    /// `Mm.w.d`: month, week (5 is the last week), and day of the week (0 is Sunday).
    Month(i64, i64, i64),
}

impl RuleDay {
    /// The day number of the rule in a year.
    fn day_in(self, year: i64) -> i64 {
        let jan1 = days_from_civil(year, 1, 1);
        match self {
            RuleDay::Julian(n) => jan1 + n - 1 + (is_leap(year) && n >= 60) as i64,
            RuleDay::ZeroBased(n) => jan1 + n,
            RuleDay::Month(m, week, weekday) => {
                let first = days_from_civil(year, m, 1);
                // 1970-01-01 was a Thursday.
                let first_weekday = (first + 4).rem_euclid(7);
                let mut day = first + (weekday - first_weekday).rem_euclid(7) + 7 * (week - 1);
                let next_month = if m == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, m + 1, 1) };
                while day >= next_month {
                    day -= 7;
                }
                day
            }
        }
    }
}

/// The daylight saving part of a POSIX TZ string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dst {
    /// The UTC offset in seconds, positive to the east.
    offset: i64,
    start: RuleDay,
    /// The local standard time of the start, in seconds after midnight.
    start_time: i64,
    end: RuleDay,
    /// The local daylight saving time of the end, in seconds after midnight.
    end_time: i64,
}

/// A POSIX TZ string: the rules after the last transition of a TZif file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PosixTz {
    /// The UTC offset of standard time in seconds, positive to the east.
    std_offset: i64,
    dst: Option<Dst>,
}

struct Cursor<'a> {
    s: &'a [u8],
    i: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            return true;
        }
        false
    }
    fn number(&mut self) -> Option<i64> {
        let start = self.i;
        let mut v = 0i64;
        while let Some(c @ b'0'..=b'9') = self.peek() {
            v = v * 10 + (c - b'0') as i64;
            self.i += 1;
        }
        (self.i > start && self.i - start <= 6).then_some(v)
    }
    /// An abbreviation: letters, or any text between `<` and `>`.
    fn name(&mut self) -> Option<()> {
        if self.eat(b'<') {
            while self.peek()? != b'>' {
                self.i += 1;
            }
            self.i += 1;
            return Some(());
        }
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        (self.i - start >= 3).then_some(())
    }
    /// `[+-]hh[:mm[:ss]]` in seconds.
    fn time(&mut self) -> Option<i64> {
        let negative = self.eat(b'-');
        if !negative {
            self.eat(b'+');
        }
        let mut v = self.number()? * 3600;
        if self.eat(b':') {
            v += self.number()? * 60;
            if self.eat(b':') {
                v += self.number()?;
            }
        }
        Some(if negative { -v } else { v })
    }
    /// A date rule and its optional time. The default time is 02:00.
    fn rule(&mut self) -> Option<(RuleDay, i64)> {
        let day = if self.eat(b'J') {
            RuleDay::Julian(self.number().filter(|n| (1..=365).contains(n))?)
        } else if self.eat(b'M') {
            let m = self.number().filter(|n| (1..=12).contains(n))?;
            self.eat(b'.').then_some(())?;
            let w = self.number().filter(|n| (1..=5).contains(n))?;
            self.eat(b'.').then_some(())?;
            let d = self.number().filter(|n| (0..=6).contains(n))?;
            RuleDay::Month(m, w, d)
        } else {
            RuleDay::ZeroBased(self.number().filter(|n| (0..=365).contains(n))?)
        };
        let time = if self.eat(b'/') { self.time()? } else { 7200 };
        Some((day, time))
    }
}

impl PosixTz {
    /// Read a POSIX TZ string, for example `EST5EDT,M3.2.0,M11.1.0`. `None` if the text is not correct.
    pub fn parse(text: &str) -> Option<PosixTz> {
        let mut c = Cursor { s: text.as_bytes(), i: 0 };
        c.name()?;
        // The offset in the text is positive to the west.
        let std_offset = -c.time()?;
        if c.i == c.s.len() {
            return Some(PosixTz { std_offset, dst: None });
        }
        c.name()?;
        let offset = if matches!(c.peek(), Some(b',') | None) { std_offset + 3600 } else { -c.time()? };
        // A text with a daylight saving name and no rule has no meaning in the TZif footer.
        c.eat(b',').then_some(())?;
        let (start, start_time) = c.rule()?;
        c.eat(b',').then_some(())?;
        let (end, end_time) = c.rule()?;
        (c.i == c.s.len()).then_some(PosixTz { std_offset, dst: Some(Dst { offset, start, start_time, end, end_time }) })
    }

    /// The instants in a year at which daylight saving time starts and ends.
    fn changes_in(&self, dst: &Dst, year: i64) -> (i64, i64) {
        let start = dst.start.day_in(year) * SECONDS_PER_DAY + dst.start_time - self.std_offset;
        let end = dst.end.day_in(year) * SECONDS_PER_DAY + dst.end_time - dst.offset;
        (start, end)
    }

    fn year_of(&self, t: i64) -> i64 {
        year_of_day((t + self.std_offset).div_euclid(SECONDS_PER_DAY))
    }

    /// The UTC offset in seconds at an instant.
    pub fn offset(&self, t: i64) -> i64 {
        let Some(dst) = &self.dst else { return self.std_offset };
        let (start, end) = self.changes_in(dst, self.year_of(t));
        let in_dst = if start <= end { start <= t && t < end } else { !(end <= t && t < start) };
        if in_dst {
            dst.offset
        } else {
            self.std_offset
        }
    }

    /// The instants near `t` at which the rule changes, in order.
    fn changes_near(&self, t: i64) -> Vec<i64> {
        let Some(dst) = &self.dst else { return Vec::new() };
        let year = self.year_of(t);
        let mut out = Vec::with_capacity(6);
        for y in year - 1..=year + 1 {
            let (start, end) = self.changes_in(dst, y);
            out.push(start);
            out.push(end);
        }
        out.sort_unstable();
        out
    }
}

/// The content of one TZif file.
#[derive(Debug, PartialEq, Eq)]
pub struct Tzif {
    /// The transition times in seconds, in order.
    times: Vec<i64>,
    /// For each transition, the UTC offset in seconds that starts at that time.
    offsets: Vec<i32>,
    /// The UTC offset before the first transition.
    first_offset: i32,
    /// The rules after the last transition.
    footer: Option<PosixTz>,
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.i.checked_add(n)?;
        let part = self.b.get(self.i..end)?;
        self.i = end;
        Some(part)
    }
    fn u32(&mut self) -> Option<usize> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?) as usize)
    }
}

/// The six counts of a TZif header: isut, isstd, leap, time, type, char.
fn header(r: &mut Reader) -> Option<(u8, [usize; 6])> {
    if r.take(4)? != b"TZif" {
        return None;
    }
    let version = r.take(1)?[0];
    r.take(15)?;
    let mut counts = [0; 6];
    for c in counts.iter_mut() {
        *c = r.u32()?;
    }
    Some((version, counts))
}

impl Tzif {
    /// Read the bytes of a TZif file. `None` if the bytes are not a TZif file.
    pub fn parse(bytes: &[u8]) -> Option<Tzif> {
        let mut r = Reader { b: bytes, i: 0 };
        let (version, mut counts) = header(&mut r)?;
        let mut time_size = 4;
        if version >= b'2' {
            // Skip the data block of version 1. The second block has 64-bit times.
            let [isut, isstd, leap, time, types, chars] = counts;
            r.take(time * 5 + types * 6 + chars + leap * 8 + isstd + isut)?;
            counts = header(&mut r)?.1;
            time_size = 8;
        }
        let [isut, isstd, leap, time, types, chars] = counts;
        if types == 0 {
            return None;
        }
        let mut times = Vec::with_capacity(time);
        for _ in 0..time {
            let raw = r.take(time_size)?;
            times.push(if time_size == 8 { i64::from_be_bytes(raw.try_into().ok()?) } else { i32::from_be_bytes(raw.try_into().ok()?) as i64 });
        }
        let indexes = r.take(time)?;
        let mut type_offsets = Vec::with_capacity(types);
        for _ in 0..types {
            let raw = r.take(6)?;
            type_offsets.push(i32::from_be_bytes(raw[..4].try_into().ok()?));
        }
        let mut offsets = Vec::with_capacity(time);
        for index in indexes {
            offsets.push(*type_offsets.get(*index as usize)?);
        }
        r.take(chars + leap * (time_size + 4) + isstd + isut)?;
        let mut footer = None;
        if version >= b'2' {
            let rest = bytes.get(r.i..)?;
            let text = rest.strip_prefix(b"\n")?;
            let end = text.iter().position(|c| *c == b'\n')?;
            let text = std::str::from_utf8(&text[..end]).ok()?;
            if !text.is_empty() {
                footer = Some(PosixTz::parse(text)?);
            }
        }
        if times.windows(2).any(|w| w[0] >= w[1]) {
            return None;
        }
        Some(Tzif { times, offsets, first_offset: type_offsets[0], footer })
    }

    /// The UTC offset in seconds at an instant.
    pub fn offset(&self, t: i64) -> i32 {
        // The number of transitions that are not after `t`.
        let n = self.times.partition_point(|x| *x <= t);
        if n == self.times.len() {
            if let Some(footer) = &self.footer {
                return footer.offset(t) as i32;
            }
        }
        match n {
            0 => self.first_offset,
            _ => self.offsets[n - 1],
        }
    }

    /// The first transition after `t`.
    pub fn next_transition(&self, t: i64) -> Option<i64> {
        let n = self.times.partition_point(|x| *x <= t);
        if let Some(time) = self.times.get(n) {
            return Some(*time);
        }
        // The footer gives the transitions after the last transition of the table.
        let last = self.times.last().copied().unwrap_or(i64::MIN);
        self.footer.as_ref()?.changes_near(t).into_iter().find(|c| *c > t && *c > last)
    }

    /// The last transition before `t`.
    pub fn previous_transition(&self, t: i64) -> Option<i64> {
        let last = self.times.last().copied().unwrap_or(i64::MIN);
        if t > last {
            if let Some(footer) = &self.footer {
                if let Some(c) = footer.changes_near(t).into_iter().rev().find(|c| *c < t && *c > last) {
                    return Some(c);
                }
            }
        }
        let n = self.times.partition_point(|x| *x < t);
        (n > 0).then(|| self.times[n - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, m: i64, d: i64, h: i64) -> i64 {
        days_from_civil(y, m, d) * SECONDS_PER_DAY + h * 3600
    }

    #[test]
    fn posix_string_of_new_york() {
        let tz = PosixTz::parse("EST5EDT,M3.2.0,M11.1.0").unwrap();
        assert_eq!(tz.offset(at(2040, 1, 15, 12)), -5 * 3600);
        assert_eq!(tz.offset(at(2040, 7, 15, 12)), -4 * 3600);
        // 2040-03-11T02:00-05:00 is the second Sunday of March.
        assert_eq!(tz.offset(at(2040, 3, 11, 7) - 1), -5 * 3600);
        assert_eq!(tz.offset(at(2040, 3, 11, 7)), -4 * 3600);
        // 2040-11-04T02:00-04:00 is the first Sunday of November.
        assert_eq!(tz.offset(at(2040, 11, 4, 6) - 1), -4 * 3600);
        assert_eq!(tz.offset(at(2040, 11, 4, 6)), -5 * 3600);
        assert_eq!(tz.changes_near(at(2040, 6, 1, 0))[2..4], [at(2040, 3, 11, 7), at(2040, 11, 4, 6)]);
    }

    #[test]
    fn posix_string_of_the_south() {
        // Daylight saving time starts in October and ends in April.
        let tz = PosixTz::parse("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(tz.offset(at(2040, 1, 15, 0)), 11 * 3600);
        assert_eq!(tz.offset(at(2040, 7, 15, 0)), 10 * 3600);
    }

    #[test]
    fn posix_string_forms() {
        assert_eq!(PosixTz::parse("<+0530>-5:30").unwrap().offset(0), 19_800);
        assert_eq!(PosixTz::parse("UTC0").unwrap().offset(0), 0);
        let tz = PosixTz::parse("<-03>3<-02>,M3.5.0/-2,M10.5.0/-1").unwrap();
        assert_eq!(tz.dst.unwrap().start_time, -7200);
        assert_eq!(PosixTz::parse("IST-2IDT,M3.4.4/26,M10.5.0").unwrap().dst.unwrap().start_time, 26 * 3600);
        assert_eq!(PosixTz::parse("CST6CDT,J60,300/1").unwrap().dst.unwrap().start, RuleDay::Julian(60));
        assert!(PosixTz::parse("EST5EDT").is_none());
        assert!(PosixTz::parse("5").is_none());
        assert!(PosixTz::parse("EST5EDT,M13.1.0,M11.1.0").is_none());
    }

    #[test]
    fn rule_days() {
        // The last Sunday of March 2024 is day 31.
        assert_eq!(RuleDay::Month(3, 5, 0).day_in(2024), days_from_civil(2024, 3, 31));
        assert_eq!(RuleDay::Julian(60).day_in(2024), days_from_civil(2024, 3, 1));
        assert_eq!(RuleDay::ZeroBased(59).day_in(2024), days_from_civil(2024, 2, 29));
    }

    /// A TZif file of version 2 with two transitions: +1 h at 1000, back to 0 at 2000, then the footer.
    fn sample(footer: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let head = |out: &mut Vec<u8>, counts: [u32; 6]| {
            out.extend(b"TZif2");
            out.extend([0; 15]);
            for c in counts {
                out.extend(c.to_be_bytes());
            }
        };
        // The data block of version 1 is empty except for one type.
        head(&mut out, [0, 0, 0, 0, 1, 1]);
        out.extend([0, 0, 0, 0, 0, 0, 0]);
        head(&mut out, [0, 0, 0, 2, 2, 1]);
        out.extend(1000i64.to_be_bytes());
        out.extend(2000i64.to_be_bytes());
        out.extend([1, 0]);
        out.extend(0i32.to_be_bytes());
        out.extend([0, 0]);
        out.extend(3600i32.to_be_bytes());
        out.extend([1, 0]);
        out.push(0);
        out.push(b'\n');
        out.extend(footer.as_bytes());
        out.push(b'\n');
        out
    }

    #[test]
    fn tzif_table() {
        let z = Tzif::parse(&sample("")).unwrap();
        assert_eq!((z.offset(999), z.offset(1000), z.offset(1999), z.offset(2000)), (0, 3600, 3600, 0));
        assert_eq!(z.next_transition(0), Some(1000));
        assert_eq!(z.next_transition(1000), Some(2000));
        assert_eq!(z.next_transition(2000), None);
        assert_eq!(z.previous_transition(1000), None);
        assert_eq!(z.previous_transition(1001), Some(1000));
        assert_eq!(z.previous_transition(5000), Some(2000));
        assert!(Tzif::parse(b"TZif").is_none());
        assert!(Tzif::parse(b"not a time zone file").is_none());
    }

    #[test]
    fn tzif_footer() {
        let z = Tzif::parse(&sample("EST5EDT,M3.2.0,M11.1.0")).unwrap();
        assert_eq!(z.offset(1500), 3600);
        assert_eq!(z.offset(at(2040, 7, 15, 12)), -4 * 3600);
        assert_eq!(z.next_transition(at(2040, 6, 1, 0)), Some(at(2040, 11, 4, 6)));
        assert_eq!(z.previous_transition(at(2040, 6, 1, 0)), Some(at(2040, 3, 11, 7)));
        // The first transition of the footer after the table: the second Sunday of March 1970.
        assert_eq!(z.next_transition(2000), Some(at(1970, 3, 8, 7)));
        assert_eq!(z.previous_transition(at(1970, 3, 8, 7)), Some(2000));
    }
}
