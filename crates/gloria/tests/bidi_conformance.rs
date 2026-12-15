//! The conformance tests of the Unicode Bidirectional Algorithm: BidiTest.txt and BidiCharacterTest.txt of the
//! Unicode Character Database. `scripts/get-ucd.sh` puts them into vendor/ucd. Without the files, the tests
//! print a line and pass.

use gloria::bidi::{self, Bracket, Class};
use std::path::PathBuf;

fn file(name: &str) -> Option<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/ucd").join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(_) => {
            println!("{} is absent: run scripts/get-ucd.sh", path.display());
            None
        }
    }
}

fn class_named(name: &str) -> Class {
    use Class::*;
    match name {
        "L" => L,
        "R" => R,
        "AL" => AL,
        "EN" => EN,
        "ES" => ES,
        "ET" => ET,
        "AN" => AN,
        "CS" => CS,
        "NSM" => NSM,
        "BN" => BN,
        "B" => B,
        "S" => S,
        "WS" => WS,
        "ON" => ON,
        "LRE" => LRE,
        "LRO" => LRO,
        "RLE" => RLE,
        "RLO" => RLO,
        "PDF" => PDF,
        "LRI" => LRI,
        "RLI" => RLI,
        "FSI" => FSI,
        "PDI" => PDI,
        _ => panic!("unknown class {name}"),
    }
}

/// The levels of a line and its visual order, as the test files write them.
fn run(classes: &[Class], brackets: &[Bracket], base: Option<u8>) -> (u8, Vec<Option<u8>>, Vec<usize>) {
    let resolved = bidi::resolve(classes, brackets, base);
    let mut levels = resolved.levels.clone();
    bidi::line_levels(classes, &mut levels, resolved.level);
    let order = bidi::visual_order(&levels, |i| bidi::removed_by_x9(classes[i]));
    let shown = levels.iter().zip(classes).map(|(l, c)| if bidi::removed_by_x9(*c) { None } else { Some(*l) }).collect();
    (resolved.level, shown, order)
}

fn parse_levels(text: &str) -> Vec<Option<u8>> {
    text.split_ascii_whitespace().map(|l| if l == "x" { None } else { Some(l.parse().unwrap()) }).collect()
}

fn parse_order(text: &str) -> Vec<usize> {
    text.split_ascii_whitespace().map(|l| l.parse().unwrap()).collect()
}

#[test]
fn bidi_test_txt() {
    let Some(text) = file("BidiTest.txt") else { return };
    let mut levels: Vec<Option<u8>> = Vec::new();
    let mut order: Vec<usize> = Vec::new();
    let (mut passed, mut failed) = (0usize, 0usize);
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap().trim_ascii();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("@Levels:") {
            levels = parse_levels(rest);
            continue;
        }
        if let Some(rest) = line.strip_prefix("@Reorder:") {
            order = parse_order(rest);
            continue;
        }
        if line.starts_with('@') {
            continue;
        }
        let (input, bits) = line.split_once(';').unwrap();
        let classes: Vec<Class> = input.split_ascii_whitespace().map(class_named).collect();
        let bits = u8::from_str_radix(bits.trim_ascii(), 16).unwrap();
        for (bit, base) in [(1, None), (2, Some(0)), (4, Some(1))] {
            if bits & bit == 0 {
                continue;
            }
            let (_, got_levels, got_order) = run(&classes, &[], base);
            if got_levels == levels && got_order == order {
                passed += 1;
            } else {
                failed += 1;
                if failed <= 10 {
                    println!("line {}: {input} base {base:?}: levels {got_levels:?} order {got_order:?}, expected {levels:?} {order:?}", number + 1);
                }
            }
        }
    }
    println!("BidiTest.txt: {passed} passed, {failed} failed");
    assert_eq!(failed, 0);
    assert!(passed > 0);
}

#[test]
fn bidi_character_test_txt() {
    let Some(text) = file("BidiCharacterTest.txt") else { return };
    let (mut passed, mut failed) = (0usize, 0usize);
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap().trim_ascii();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(';').collect();
        let chars: Vec<char> =
            fields[0].split_ascii_whitespace().map(|c| char::from_u32(u32::from_str_radix(c, 16).unwrap()).unwrap()).collect();
        let base = match fields[1] {
            "0" => Some(0),
            "1" => Some(1),
            _ => None,
        };
        let para: u8 = fields[2].parse().unwrap();
        let levels = parse_levels(fields[3]);
        let order = parse_order(fields[4]);
        let classes: Vec<Class> = chars.iter().map(|&c| bidi::class(c)).collect();
        let brackets: Vec<Bracket> = chars.iter().map(|&c| bidi::bracket(c)).collect();
        let (got_para, got_levels, got_order) = run(&classes, &brackets, base);
        if got_para == para && got_levels == levels && got_order == order {
            passed += 1;
        } else {
            failed += 1;
            if failed <= 10 {
                println!("line {}: {}: para {got_para} levels {got_levels:?} order {got_order:?}", number + 1, fields[0]);
            }
        }
    }
    println!("BidiCharacterTest.txt: {passed} passed, {failed} failed");
    assert_eq!(failed, 0);
    assert!(passed > 0);
}
