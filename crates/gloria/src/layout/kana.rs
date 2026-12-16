//! The character maps of `text-transform` (CSS Text 3, section 2.1): `full-width` and `full-size-kana`.

/// The characters of U+FF61 to U+FF9D in their full-width form (the `<narrow>` mappings of UnicodeData.txt).
const KATAKANA: &str =
    "\u{3002}\u{300C}\u{300D}\u{3001}\u{30FB}\u{30F2}\u{30A1}\u{30A3}\u{30A5}\u{30A7}\u{30A9}\u{30E3}\
     \u{30E5}\u{30E7}\u{30C3}\u{30FC}\u{30A2}\u{30A4}\u{30A6}\u{30A8}\u{30AA}\u{30AB}\u{30AD}\u{30AF}\
     \u{30B1}\u{30B3}\u{30B5}\u{30B7}\u{30B9}\u{30BB}\u{30BD}\u{30BF}\u{30C1}\u{30C4}\u{30C6}\u{30C8}\
     \u{30CA}\u{30CB}\u{30CC}\u{30CD}\u{30CE}\u{30CF}\u{30D2}\u{30D5}\u{30D8}\u{30DB}\u{30DE}\u{30DF}\
     \u{30E0}\u{30E1}\u{30E2}\u{30E4}\u{30E6}\u{30E8}\u{30E9}\u{30EA}\u{30EB}\u{30EC}\u{30ED}\u{30EF}\
     \u{30F3}";

/// Each small kana, and the full-size kana after it (CSS Text 3, appendix G).
const SMALL_KANA: &str =
    "\u{3041}\u{3042}\u{3043}\u{3044}\u{3045}\u{3046}\u{3047}\u{3048}\u{3049}\u{304A}\u{3095}\u{304B}\
     \u{3096}\u{3051}\u{3063}\u{3064}\u{3083}\u{3084}\u{3085}\u{3086}\u{3087}\u{3088}\u{308E}\u{308F}\
     \u{30A1}\u{30A2}\u{30A3}\u{30A4}\u{30A5}\u{30A6}\u{30A7}\u{30A8}\u{30A9}\u{30AA}\u{30F5}\u{30AB}\
     \u{31F0}\u{30AF}\u{30F6}\u{30B1}\u{31F1}\u{30B7}\u{31F2}\u{30B9}\u{30C3}\u{30C4}\u{31F3}\u{30C8}\
     \u{31F4}\u{30CC}\u{31F5}\u{30CF}\u{31F6}\u{30D2}\u{31F7}\u{30D5}\u{31F8}\u{30D8}\u{31F9}\u{30DB}\
     \u{31FA}\u{30E0}\u{30E3}\u{30E4}\u{30E5}\u{30E6}\u{30E7}\u{30E8}\u{31FB}\u{30E9}\u{31FC}\u{30EA}\
     \u{31FD}\u{30EB}\u{31FE}\u{30EC}\u{31FF}\u{30ED}\u{30EE}\u{30EF}\u{FF67}\u{FF71}\u{FF68}\u{FF72}\
     \u{FF69}\u{FF73}\u{FF6A}\u{FF74}\u{FF6B}\u{FF75}\u{FF6F}\u{FF82}\u{FF6C}\u{FF94}\u{FF6D}\u{FF95}\
     \u{FF6E}\u{FF96}";

/// The full-width form of a character, or the character.
pub fn full_width(c: char) -> char {
    let code = c as u32;
    let wide = match code {
        0x20 => 0x3000,
        0x21..=0x7E => code + 0xFEE0,
        0xA2 => 0xFFE0,
        0xA3 => 0xFFE1,
        0xAC => 0xFFE2,
        0xAF => 0xFFE3,
        0xA6 => 0xFFE4,
        0xA5 => 0xFFE5,
        0x20A9 => 0xFFE6,
        0x2985 => 0xFF5F,
        0x2986 => 0xFF60,
        0xFF61..=0xFF9D => return KATAKANA.chars().nth((code - 0xFF61) as usize).unwrap_or(c),
        // The marks for the sound of a kana combine with the kana before them.
        0xFF9E => 0x3099,
        0xFF9F => 0x309A,
        0xFFA0 => 0x3164,
        0xFFA1..=0xFFBE => code - 0xFFA1 + 0x3131,
        0xFFC2..=0xFFC7 => code - 0xFFC2 + 0x314F,
        0xFFCA..=0xFFCF => code - 0xFFCA + 0x3155,
        0xFFD2..=0xFFD7 => code - 0xFFD2 + 0x315B,
        0xFFDA..=0xFFDC => code - 0xFFDA + 0x3161,
        0xFFE8 => 0x2502,
        0xFFE9..=0xFFEC => code - 0xFFE9 + 0x2190,
        0xFFED => 0x25A0,
        0xFFEE => 0x25CB,
        _ => return c,
    };
    char::from_u32(wide).unwrap_or(c)
}

/// The full-size form of a small kana, or the character.
pub fn full_size_kana(c: char) -> char {
    if !matches!(c as u32, 0x3041..=0x31FF | 0xFF67..=0xFF6F) {
        return c;
    }
    let mut pairs = SMALL_KANA.chars();
    while let (Some(small), Some(full)) = (pairs.next(), pairs.next()) {
        if small == c {
            return full;
        }
    }
    c
}
