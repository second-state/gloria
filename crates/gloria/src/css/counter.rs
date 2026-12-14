//! The text of a counter value in the predefined counter styles (CSS Counter Styles Level 3, sections 6 and 7).

use crate::style::CounterStyle;

const HIRAGANA: &str = "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん";
const KATAKANA: &str = "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン";
const HIRAGANA_IROHA: &str = "いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす";
const KATAKANA_IROHA: &str = "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス";
/// The lower-case Greek letters without the final sigma.
const GREEK: &str = "αβγδεζηθικλμνξοπρστυφχψω";

fn roman(mut n: u32, upper: bool) -> String {
    const TABLE: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, text) in TABLE {
        while n >= value {
            out.push_str(text);
            n -= value;
        }
    }
    if upper {
        out.to_ascii_uppercase()
    } else {
        out
    }
}

/// An alphabetic system: `a`, `b`, ..., `z`, `aa`, `ab`, and so on. `n` is 1 or more.
fn alphabetic(mut n: u32, symbols: &[char]) -> String {
    let base = symbols.len() as u32;
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(symbols[(n % base) as usize]);
        n /= base;
    }
    out.iter().rev().collect()
}

/// A numeric system: the decimal digits of `n` with other characters. `zero` is the character for 0.
fn numeric(n: i32, zero: u32) -> String {
    let mut out = String::new();
    if n < 0 {
        out.push('-');
    }
    for d in n.unsigned_abs().to_string().chars() {
        out.push(char::from_u32(zero + d.to_digit(10).unwrap_or(0)).unwrap_or(d));
    }
    out
}

fn cjk_decimal(n: u32) -> String {
    const DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    n.to_string().chars().map(|c| DIGITS[c.to_digit(10).unwrap_or(0) as usize]).collect()
}

/// The Chinese styles of section 7.2. `n` is from -9999 to 9999.
fn chinese(n: i32, digits: &[char; 10], markers: &[char; 3], negative: char, informal: bool) -> String {
    if n == 0 {
        return digits[0].to_string();
    }
    let mut out = String::new();
    if n < 0 {
        out.push(negative);
    }
    let v = n.unsigned_abs();
    let parts = [v / 1000 % 10, v / 100 % 10, v / 10 % 10, v % 10];
    // A run of zeros between two digits is one zero. The zeros at the start and at the end go away.
    let mut started = false;
    let mut zero = false;
    for (i, d) in parts.iter().enumerate() {
        if *d == 0 {
            zero = started;
            continue;
        }
        if zero {
            out.push(digits[0]);
            zero = false;
        }
        // In the informal styles, the numbers 10 to 19 do not have the digit for the tens.
        if !(informal && i == 2 && *d == 1 && (10..20).contains(&v)) {
            out.push(digits[*d as usize]);
        }
        if i < 3 {
            out.push(markers[2 - i]);
        }
        started = true;
    }
    out
}

/// The text of the number `n` in a counter style, without a prefix and a suffix.
/// A number that the style cannot show is a decimal number.
pub fn counter_text(style: CounterStyle, n: i32) -> String {
    let chars = |s: &str| -> Vec<char> { s.chars().collect() };
    let alpha = |symbols: Vec<char>| if n >= 1 { alphabetic(n as u32, &symbols) } else { n.to_string() };
    const SIMP: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    const SIMP_FORMAL: [char; 10] = ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'];
    const TRAD_FORMAL: [char; 10] = ['零', '壹', '貳', '參', '肆', '伍', '陸', '柒', '捌', '玖'];
    const MARKERS: [char; 3] = ['十', '百', '千'];
    const MARKERS_FORMAL: [char; 3] = ['拾', '佰', '仟'];
    let longhand = |digits: &[char; 10], markers: &[char; 3], negative: char, informal: bool| {
        if (-9999..=9999).contains(&n) {
            chinese(n, digits, markers, negative, informal)
        } else if n >= 0 {
            cjk_decimal(n as u32)
        } else {
            n.to_string()
        }
    };
    match style {
        CounterStyle::Disc => "\u{2022}".to_string(),
        CounterStyle::Circle => "\u{25E6}".to_string(),
        CounterStyle::Square => "\u{25AA}".to_string(),
        CounterStyle::DisclosureOpen => "\u{25BE}".to_string(),
        CounterStyle::DisclosureClosed => "\u{25B8}".to_string(),
        CounterStyle::Decimal => n.to_string(),
        CounterStyle::DecimalLeadingZero => {
            if n < 0 {
                format!("-{:02}", n.unsigned_abs())
            } else {
                format!("{n:02}")
            }
        }
        CounterStyle::LowerAlpha => alpha(('a'..='z').collect()),
        CounterStyle::UpperAlpha => alpha(('A'..='Z').collect()),
        CounterStyle::LowerGreek => alpha(chars(GREEK)),
        CounterStyle::Hiragana => alpha(chars(HIRAGANA)),
        CounterStyle::Katakana => alpha(chars(KATAKANA)),
        CounterStyle::HiraganaIroha => alpha(chars(HIRAGANA_IROHA)),
        CounterStyle::KatakanaIroha => alpha(chars(KATAKANA_IROHA)),
        CounterStyle::LowerRoman | CounterStyle::UpperRoman => {
            if (1..=3999).contains(&n) {
                roman(n as u32, style == CounterStyle::UpperRoman)
            } else {
                n.to_string()
            }
        }
        CounterStyle::ArabicIndic => numeric(n, 0x0660),
        CounterStyle::Persian => numeric(n, 0x06F0),
        CounterStyle::Devanagari => numeric(n, 0x0966),
        CounterStyle::Bengali => numeric(n, 0x09E6),
        CounterStyle::Thai => numeric(n, 0x0E50),
        CounterStyle::CjkDecimal => {
            if n >= 0 {
                cjk_decimal(n as u32)
            } else {
                n.to_string()
            }
        }
        CounterStyle::SimpChineseInformal => longhand(&SIMP, &MARKERS, '负', true),
        CounterStyle::SimpChineseFormal => longhand(&SIMP_FORMAL, &MARKERS_FORMAL, '负', false),
        CounterStyle::TradChineseInformal => longhand(&SIMP, &MARKERS, '負', true),
        CounterStyle::TradChineseFormal => longhand(&TRAD_FORMAL, &MARKERS_FORMAL, '負', false),
    }
}

/// True for a style whose marker is a drawn shape, not text.
pub fn is_bullet(style: CounterStyle) -> bool {
    matches!(style, CounterStyle::Disc | CounterStyle::Circle | CounterStyle::Square)
}

/// The text after the number in the marker of a list item. The space of the suffix is not part of it: the marker
/// box has a gap.
pub fn suffix(style: CounterStyle) -> &'static str {
    match style {
        CounterStyle::Disc
        | CounterStyle::Circle
        | CounterStyle::Square
        | CounterStyle::DisclosureOpen
        | CounterStyle::DisclosureClosed => "",
        CounterStyle::CjkDecimal
        | CounterStyle::SimpChineseInformal
        | CounterStyle::SimpChineseFormal
        | CounterStyle::TradChineseInformal
        | CounterStyle::TradChineseFormal
        | CounterStyle::Hiragana
        | CounterStyle::Katakana
        | CounterStyle::HiraganaIroha
        | CounterStyle::KatakanaIroha => "\u{3001}",
        _ => ".",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CounterStyle as S;

    #[test]
    fn the_predefined_styles() {
        let t = |s, n| counter_text(s, n);
        assert_eq!(t(S::Decimal, -3), "-3");
        assert_eq!(t(S::DecimalLeadingZero, 7), "07");
        assert_eq!(t(S::DecimalLeadingZero, 123), "123");
        assert_eq!(t(S::DecimalLeadingZero, -7), "-07");
        assert_eq!(t(S::LowerAlpha, 1), "a");
        assert_eq!(t(S::LowerAlpha, 26), "z");
        assert_eq!(t(S::LowerAlpha, 27), "aa");
        assert_eq!(t(S::UpperAlpha, 28), "AB");
        assert_eq!(t(S::UpperAlpha, 0), "0");
        assert_eq!(t(S::LowerRoman, 1994), "mcmxciv");
        assert_eq!(t(S::UpperRoman, 14), "XIV");
        assert_eq!(t(S::UpperRoman, 4000), "4000");
        assert_eq!(t(S::LowerGreek, 1), "α");
        assert_eq!(t(S::LowerGreek, 18), "σ");
        assert_eq!(t(S::LowerGreek, 24), "ω");
        assert_eq!(t(S::LowerGreek, 25), "αα");
        assert_eq!(t(S::Hiragana, 1), "あ");
        assert_eq!(t(S::Hiragana, 48), "ん");
        assert_eq!(t(S::Hiragana, 49), "ああ");
        assert_eq!(t(S::Katakana, 6), "カ");
        assert_eq!(t(S::HiraganaIroha, 47), "す");
        assert_eq!(t(S::KatakanaIroha, 3), "ハ");
        assert_eq!(t(S::ArabicIndic, 12), "١٢");
        assert_eq!(t(S::Persian, 90), "۹۰");
        assert_eq!(t(S::Devanagari, 5), "५");
        assert_eq!(t(S::Thai, 10), "๑๐");
        assert_eq!(t(S::CjkDecimal, 105), "一〇五");
        assert_eq!(t(S::Disc, 4), "•");
    }

    #[test]
    fn the_chinese_styles() {
        let t = |s, n| counter_text(s, n);
        let cases = [
            (0, "零"),
            (1, "一"),
            (10, "十"),
            (11, "十一"),
            (19, "十九"),
            (20, "二十"),
            (21, "二十一"),
            (100, "一百"),
            (101, "一百零一"),
            (110, "一百一十"),
            (111, "一百一十一"),
            (1000, "一千"),
            (1001, "一千零一"),
            (1010, "一千零一十"),
            (1100, "一千一百"),
            (9999, "九千九百九十九"),
            (-12, "负十二"),
        ];
        for (n, text) in cases {
            assert_eq!(t(S::SimpChineseInformal, n), text, "{n}");
        }
        assert_eq!(t(S::TradChineseInformal, -12), "負十二");
        assert_eq!(t(S::SimpChineseFormal, 10), "壹拾");
        assert_eq!(t(S::SimpChineseFormal, 1234), "壹仟贰佰叁拾肆");
        assert_eq!(t(S::TradChineseFormal, 2036), "貳仟零參拾陸");
        // A number outside of the range of the style uses `cjk-decimal`.
        assert_eq!(t(S::SimpChineseInformal, 10000), "一〇〇〇〇");
    }
}
