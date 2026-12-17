//! The conformance files of the CLDR root collation (UTS 10, "Conformance Tests"): each line is not smaller than the line
//! before it. `scripts/get-cldr.sh` puts the files into vendor/cldr-collation. Without the files, the test prints a line and
//! passes.
#![cfg(feature = "all-locales")]

use gloria_js::locale_data::comparer;
use gloria_locale_data::Cldr;
use std::cmp::Ordering;
use std::path::PathBuf;

fn run(name: &str, shifted: bool) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../vendor/cldr-collation/common/uca").join(name);
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("{} is absent: run scripts/get-cldr.sh", path.display());
        return;
    };
    let mut compare = comparer(&Cldr, "en", "standard", shifted, if shifted { 4 } else { 3 }).expect("the crate has the root");
    let mut last: Option<(Vec<u16>, &str)> = None;
    let (mut total, mut failures) = (0, Vec::new());
    for line in text.lines() {
        let line = line.split(['#', ';']).next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        // Some lines have a surrogate without a partner.
        let units: Vec<u16> = line
            .split(' ')
            .flat_map(|c| {
                let c = u32::from_str_radix(c, 16).expect("a code point");
                match char::from_u32(c) {
                    Some(c) => c.encode_utf16(&mut [0; 2]).to_vec(),
                    None => vec![c as u16],
                }
            })
            .collect();
        if let Some((before, text)) = &last {
            total += 1;
            if compare(before, &units) == Ordering::Greater {
                failures.push(format!("{text} > {line}"));
            }
        }
        last = Some((units, line));
    }
    println!("{name}: {} of {total} tests pass", total - failures.len());
    assert!(failures.is_empty(), "{} failures, the first: {:?}", failures.len(), &failures[..failures.len().min(20)]);
}

#[test]
fn non_ignorable() {
    run("CollationTest_CLDR_NON_IGNORABLE_SHORT.txt", false);
}

#[test]
fn shifted() {
    run("CollationTest_CLDR_SHIFTED_SHORT.txt", true);
}
