//! The conformance test of the Unicode Line Breaking Algorithm: LineBreakTest.txt of the Unicode Character
//! Database. `scripts/get-ucd.sh` puts it into vendor/ucd. Without the file, the test prints a line and passes.

use gloria::linebreak::{self, Break, Entry};
use std::path::PathBuf;

#[test]
fn line_break_test() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/ucd/LineBreakTest.txt");
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("{} is absent: run scripts/get-ucd.sh", path.display());
        return;
    };
    assert!(text.starts_with(&format!("# LineBreakTest-{}.txt", linebreak::UNICODE_VERSION)), "the version of the file");
    let mut tests = 0;
    let mut failures = Vec::new();
    let mut breaks = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let data = line.split('#').next().unwrap_or("");
        if data.trim_ascii().is_empty() {
            continue;
        }
        // The line is: mark, code point, mark, code point, ..., mark.
        let mut entries: Vec<Entry> = Vec::new();
        let mut expected: Vec<bool> = Vec::new();
        for part in data.split_ascii_whitespace() {
            match part {
                "÷" => expected.push(true),
                "×" => expected.push(false),
                hex => entries.push(linebreak::entry(char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap())),
            }
        }
        assert_eq!(expected.len(), entries.len() + 1, "line {}", number + 1);
        breaks.clear();
        linebreak::find_breaks(&entries, &mut breaks);
        // The end of the text is a break (rule LB3).
        let mut found: Vec<bool> = breaks.iter().map(|b| *b != Break::No).collect();
        found.push(true);
        tests += 1;
        if found != expected {
            failures.push(format!("line {}: {}", number + 1, line));
        }
    }
    println!("LineBreakTest.txt: {} of {} tests pass", tests - failures.len(), tests);
    for f in failures.iter().take(40) {
        println!("{f}");
    }
    assert!(failures.is_empty(), "{} of {} tests fail", failures.len(), tests);
    assert!(tests > 19000, "the file has its tests");
}
