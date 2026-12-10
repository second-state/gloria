// Write crates/gloria-js/src/builtins/temporal/caldata.rs: the tables of the calendars that have no arithmetic rule.
//
// Usage: node scripts/gen-calendar-tables.js crates/gloria-js/src/builtins/temporal/caldata.rs
//
// The Chinese and Dangi calendars come from a calculation of the new moons and of the longitude of the sun
// (Jean Meeus, "Astronomical Algorithms", chapters 25 and 49). The script reports each new moon and each solar term
// that is near a midnight, because a small error of the calculation can then change the calendar.
// The Umm al-Qura calendar and the corrections of the Persian calendar come from the ICU library of Node.

const fs = require('fs');
const DAY = 86400000;
const rad = Math.PI / 180;
const sin = (deg) => Math.sin(deg * rad);

// ---- Astronomy ----

// TT minus UT in seconds (Espenak and Meeus, 2006).
function deltaT(y) {
  let t;
  if (y < 1900) { t = y - 1860; return 7.62 + 0.5737 * t - 0.251754 * t ** 2 + 0.01680668 * t ** 3 - 0.0004473624 * t ** 4 + t ** 5 / 233174; }
  if (y < 1920) { t = y - 1900; return -2.79 + 1.494119 * t - 0.0598939 * t ** 2 + 0.0061966 * t ** 3 - 0.000197 * t ** 4; }
  if (y < 1941) { t = y - 1920; return 21.20 + 0.84493 * t - 0.076100 * t ** 2 + 0.0020936 * t ** 3; }
  if (y < 1961) { t = y - 1950; return 29.07 + 0.407 * t - t ** 2 / 233 + t ** 3 / 2547; }
  if (y < 1986) { t = y - 1975; return 45.45 + 1.067 * t - t ** 2 / 260 - t ** 3 / 718; }
  if (y < 2005) { t = y - 2000; return 63.86 + 0.3345 * t - 0.060374 * t ** 2 + 0.0017275 * t ** 3 + 0.000651814 * t ** 4 + 0.00002373599 * t ** 5; }
  if (y < 2050) { t = y - 2000; return 62.92 + 0.32217 * t + 0.005589 * t ** 2; }
  return -20 + 32 * ((y - 1820) / 100) ** 2 - 0.5628 * (2150 - y);
}
const yearOfJd = (jd) => 2000 + (jd - 2451545) / 365.25;
const toUt = (jde) => jde - deltaT(yearOfJd(jde)) / 86400;
const toTt = (jd) => jd + deltaT(yearOfJd(jd)) / 86400;

// The Julian day (UT) of the new moon with the number k. The new moon 0 is on 2000-01-06.
function newMoon(k) {
  const T = k / 1236.85;
  const E = 1 - 0.002516 * T - 0.0000074 * T * T;
  const M = 2.5534 + 29.10535670 * k - 0.0000014 * T * T - 0.00000011 * T ** 3;
  const Mp = 201.5643 + 385.81693528 * k + 0.0107582 * T * T + 0.00001238 * T ** 3 - 0.000000058 * T ** 4;
  const F = 160.7108 + 390.67050284 * k - 0.0016118 * T * T - 0.00000227 * T ** 3 + 0.000000011 * T ** 4;
  const O = 124.7746 - 1.56375588 * k + 0.0020672 * T * T + 0.00000215 * T ** 3;
  let jde = 2451550.09766 + 29.530588861 * k + 0.00015437 * T * T - 0.000000150 * T ** 3 + 0.00000000073 * T ** 4;
  jde += -0.40720 * sin(Mp) + 0.17241 * E * sin(M) + 0.01608 * sin(2 * Mp) + 0.01039 * sin(2 * F)
    + 0.00739 * E * sin(Mp - M) - 0.00514 * E * sin(Mp + M) + 0.00208 * E * E * sin(2 * M) - 0.00111 * sin(Mp - 2 * F)
    - 0.00057 * sin(Mp + 2 * F) + 0.00056 * E * sin(2 * Mp + M) - 0.00042 * sin(3 * Mp) + 0.00042 * E * sin(M + 2 * F)
    + 0.00038 * E * sin(M - 2 * F) - 0.00024 * E * sin(2 * Mp - M) - 0.00017 * sin(O) - 0.00007 * sin(Mp + 2 * M)
    + 0.00004 * sin(2 * Mp - 2 * F) + 0.00004 * sin(3 * M) + 0.00003 * sin(Mp + M - 2 * F) + 0.00003 * sin(2 * Mp + 2 * F)
    - 0.00003 * sin(Mp + M + 2 * F) + 0.00003 * sin(Mp - M + 2 * F) - 0.00002 * sin(Mp - M - 2 * F) - 0.00002 * sin(3 * Mp + M)
    + 0.00002 * sin(4 * Mp);
  const A = [
    [299.77 + 0.107408 * k - 0.009173 * T * T, 325], [251.88 + 0.016321 * k, 165], [251.83 + 26.651886 * k, 164],
    [349.42 + 36.412478 * k, 126], [84.66 + 18.206239 * k, 110], [141.74 + 53.303771 * k, 62], [207.14 + 2.453732 * k, 60],
    [154.84 + 7.306860 * k, 56], [34.52 + 27.261239 * k, 47], [207.19 + 0.121824 * k, 42], [291.34 + 1.844379 * k, 40],
    [161.72 + 24.198154 * k, 37], [239.56 + 25.513099 * k, 35], [331.55 + 3.592518 * k, 23],
  ];
  for (const [a, c] of A) jde += c * 1e-6 * sin(a);
  return toUt(jde);
}

// The apparent longitude of the sun in degrees at a Julian day (UT). The error is 0.01 degrees at most.
function sunLongitude(jd) {
  const T = (toTt(jd) - 2451545) / 36525;
  const L0 = 280.46646 + 36000.76983 * T + 0.0003032 * T * T;
  const M = 357.52911 + 35999.05029 * T - 0.0001537 * T * T;
  const C = (1.914602 - 0.004817 * T - 0.000014 * T * T) * sin(M) + (0.019993 - 0.000101 * T) * sin(2 * M) + 0.000289 * sin(3 * M);
  const lambda = L0 + C - 0.00569 - 0.00478 * sin(125.04 - 1934.136 * T);
  return ((lambda % 360) + 360) % 360;
}

// The Julian day (UT) near `jd` at which the longitude of the sun is `target` degrees.
function sunAt(target, jd) {
  for (let i = 0; i < 8; i++) {
    const diff = ((target - sunLongitude(jd) + 540) % 360) - 180;
    jd += diff * 365.2422 / 360;
  }
  return jd;
}

const jdOfDate = (y, m, d) => Date.UTC(y, m - 1, d) / DAY + 2440587.5;
// The number of days from 1970-01-01 to the local date of an instant.
const localDay = (jd, hours) => Math.floor(jd - 2440587.5 + hours / 24);
const midnight = (day, hours) => day + 2440587.5 - hours / 24;

// The UTC offsets in hours of the two calendars.
const beijing = (jd) => (jd < jdOfDate(1929, 1, 1) ? 1397 / 180 : 8);
function seoul(jd) {
  if (jd < jdOfDate(1908, 4, 1)) return 3809 / 450;
  if (jd < jdOfDate(1912, 1, 1)) return 8.5;
  if (jd < jdOfDate(1954, 3, 21)) return 9;
  if (jd < jdOfDate(1961, 8, 10)) return 8.5;
  return 9;
}

const warnings = [];

// The months of a lunisolar calendar of East Asia for the years `first` to `last`: one number for each year.
function lunisolar(name, zone, first, last) {
  // The local day of each new moon.
  const moons = [];
  const k0 = Math.floor((first - 2 - 2000) * 12.3685);
  for (let k = k0; ; k++) {
    const jd = newMoon(k);
    const hours = zone(jd);
    const day = localDay(jd, hours);
    const fraction = jd - 2440587.5 + hours / 24 - day;
    const minutes = Math.min(fraction, 1 - fraction) * 1440;
    if (minutes < 10) warnings.push(`${name}: the new moon of ${new Date(day * DAY).toISOString().slice(0, 10)} is ${minutes.toFixed(1)} minutes from midnight`);
    moons.push(day);
    if (jd > jdOfDate(last + 2, 3, 1)) break;
  }
  // The index of the major solar term at the start of a local day.
  const term = (day) => {
    const jd = midnight(day, zone(midnight(day, 8)));
    const lambda = sunLongitude(jd);
    const edge = Math.min(lambda % 30, 30 - (lambda % 30)) * 1440 * 365.2422 / 360;
    if (edge < 30) warnings.push(`${name}: a solar term is ${edge.toFixed(1)} minutes from the start of ${new Date(day * DAY).toISOString().slice(0, 10)}`);
    return Math.floor(lambda / 30);
  };
  // The index in `moons` of the month 11 of a year: the month that contains the winter solstice.
  const month11 = (y) => {
    const jd = sunAt(270, jdOfDate(y, 12, 21));
    const solstice = localDay(jd, zone(jd));
    let i = moons.findIndex((d) => d > solstice) - 1;
    return i;
  };
  // The number and the leap flag of each month.
  const info = new Map();
  for (let y = first - 1; y <= last + 1; y++) {
    const [a, b] = [month11(y - 1), month11(y)];
    let leap = b - a === 13;
    let number = 11;
    for (let i = a; i < b; i++) {
      if (leap && i > a && term(moons[i]) === term(moons[i + 1])) {
        info.set(i, { number: ((number + 10) % 12) + 1, leap: true });
        leap = false;
        continue;
      }
      info.set(i, { number, leap: false });
      number = (number % 12) + 1;
    }
  }
  const start = (y) => [...info.entries()].find(([i, m]) => m.number === 1 && !m.leap && new Date(moons[i] * DAY).getUTCFullYear() === y)[0];
  const out = [];
  for (let y = first; y <= last; y++) {
    const [a, b] = [start(y), start(y + 1)];
    let bits = 0, leapMonth = 0;
    for (let i = a; i < b; i++) {
      const length = moons[i + 1] - moons[i];
      if (length !== 29 && length !== 30) throw new Error(`${name} ${y}: a month of ${length} days`);
      if (length === 30) bits |= 1 << (i - a);
      if (info.get(i).leap) leapMonth = i - a + 1;
    }
    if (b - a !== (leapMonth ? 13 : 12)) throw new Error(`${name} ${y}: ${b - a} months`);
    const offset = moons[a] - Date.UTC(y, 0, 1) / DAY;
    if (offset < 0 || offset > 63) throw new Error('offset');
    out.push(bits | (leapMonth << 13) | (offset << 17));
  }
  return out;
}

// ---- The ICU library ----

function parts(fmt, t) { const o = {}; for (const p of fmt.formatToParts(new Date(t))) o[p.type] = p.value; return o; }
const numeric = { timeZone: 'UTC', year: 'numeric', month: 'numeric', day: 'numeric' };

function umalqura() {
  const fmt = new Intl.DateTimeFormat('en-u-ca-islamic-umalqura', numeric);
  const starts = [];
  for (let t = Date.UTC(1882, 0, 1); t < Date.UTC(2176, 0, 1); t += DAY) { const p = parts(fmt, t); if (p.day === '1') starts.push({ y: parseInt(p.year), m: Number(p.month), t }); }
  const out = [];
  for (let y = 1300; y <= 1600; y++) {
    let bits = 0;
    for (let m = 1; m <= 12; m++) {
      const i = starts.findIndex((s) => s.y === y && s.m === m);
      const length = (starts[i + 1].t - starts[i].t) / DAY;
      if (length !== 29 && length !== 30) throw new Error('length');
      if (length === 30) bits |= 1 << (m - 1);
    }
    out.push(bits);
  }
  return out;
}

function persian() {
  const fmt = new Intl.DateTimeFormat('en-u-ca-persian', numeric);
  const rule = (y) => -492268 + 365 * (y - 1) + Math.floor((8 * y + 21) / 33);
  const out = [];
  for (let y = 1; y <= 3300; y++) {
    let found = null;
    for (let k = -3; k <= 3; k++) { const p = parts(fmt, (rule(y) + k) * DAY); if (p.month === '1' && p.day === '1' && parseInt(p.year) === y) found = k; }
    if (found === -1) out.push(y - 1);
    else if (found !== 0) throw new Error('persian ' + y + ' ' + found);
  }
  return out;
}

// The same data as `lunisolar` from the ICU library, for a comparison. The ICU library has errors in some years.
function lunisolarIcu(cal, first, last) {
  const fmt = new Intl.DateTimeFormat('en-u-ca-' + cal, numeric);
  const years = {};
  let cur = null;
  for (let t = Date.UTC(first - 1, 11, 1); t < Date.UTC(last + 1, 3, 1); t += DAY) {
    const p = parts(fmt, t);
    if (p.day !== '1') continue;
    const leap = /bis/.test(p.month);
    if (parseInt(p.month, 10) === 1 && !leap) cur = years[Number(p.relatedYear)] = { start: t, months: [] };
    if (cur) cur.months.push({ t, leap });
  }
  const out = [];
  for (let y = first; y <= last; y++) {
    const info = years[y], next = years[y + 1];
    let bits = 0, leapMonth = 0;
    info.months.forEach((mo, i) => {
      const end = i + 1 < info.months.length ? info.months[i + 1].t : next.start;
      if ((end - mo.t) / DAY === 30) bits |= 1 << i;
      if (mo.leap) leapMonth = i + 1;
    });
    out.push(bits | (leapMonth << 13) | (((info.start - Date.UTC(y, 0, 1)) / DAY) << 17));
  }
  return out;
}

// ---- Output ----

function rust(doc, name, ty, list, per, hex) {
  let s = `${doc}\npub const ${name}: [${ty}; ${list.length}] = [\n`;
  for (let i = 0; i < list.length; i += per) s += '    ' + list.slice(i, i + per).map((v) => (hex ? '0x' + v.toString(16) : String(v))).join(', ') + ',\n';
  return s + '];\n';
}
const doc = (name) => `/// The years of the ${name} calendar from FIRST_LUNISOLAR_YEAR. The year is the ISO year in which the calendar year starts.
/// Bits 0 to 12: bit \`i\` is 1 when the month \`i + 1\` has 30 days, and 0 when it has 29 days.
/// Bits 13 to 16: the number of the leap month in the year, or 0 when the year has no leap month.
/// Bits 17 to 22: the number of days from January 1 of the ISO year to the first day of the calendar year.`;

const FIRST = 1899;
const chinese = lunisolar('chinese', beijing, FIRST, 2100);
const dangi = lunisolar('dangi', seoul, FIRST, 2050);
for (const [name, table] of [['chinese', chinese], ['dangi', dangi]]) {
  const icu = lunisolarIcu(name, FIRST, FIRST + table.length - 1);
  const differ = table.map((v, i) => (v === icu[i] ? null : FIRST + i)).filter((y) => y !== null);
  console.log(`${name}: the years that are different in the ICU library: ${differ.join(' ') || 'none'}`);
}
console.log(warnings.join('\n'));

let src = `//! Tables for the calendars that an arithmetic rule cannot give. \`scripts/gen-calendar-tables.js\` writes this file.
//! The Chinese and Dangi tables come from a calculation of the new moons and of the solar terms.
//! The Umm al-Qura table and the Persian list come from the ICU library, release ${process.versions.icu}.

pub const FIRST_LUNISOLAR_YEAR: i64 = ${FIRST};

`;
src += rust(doc('Chinese'), 'CHINESE', 'u32', chinese, 10, true) + '\n';
src += rust(doc('Dangi'), 'DANGI', 'u32', dangi, 10, true) + '\n';
src += 'pub const FIRST_UMALQURA_YEAR: i64 = 1300;\n\n';
src += rust('/// The years of the Umm al-Qura calendar from FIRST_UMALQURA_YEAR.\n/// Bit `i` is 1 when the month `i + 1` has 30 days, and 0 when it has 29 days.', 'UMALQURA', 'u16', umalqura(), 12, true) + '\n';
src += rust('/// The years of the Persian calendar that the 33-year rule makes a leap year, but that are not a leap year.\n/// The subsequent year is a leap year.', 'PERSIAN_NOT_LEAP', 'i64', persian(), 16, false);
fs.writeFileSync(process.argv[2], src);
