//! The survey of CSS: each property, value, selector, at-rule, and media query of `tests/chrome/survey/values.js`, with
//! the answers of Chrome 159 in the `.txt` files there (`chrome.py survey/*.html` writes them).
//! `survey/accepted.txt` has the differences that stay, with the reason for each group. A difference that is not in the
//! list fails the test, and a difference in the list that is gone fails it too.
//!
//! To see the differences of some names only: `SURVEY=width,color cargo test -p gloria-ref --test css_survey`.

use gloria::host::{ManualClock, TestEntropy};
use gloria::page::{Hosts, Page, Viewport};
use gloria_ref::{load_page, CosmicText, FileNetwork, SharedText};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const BAR: &str = " ¦ ";

/// The lines that the page `path` writes, and the values of each line.
fn survey(path: &Path) -> (String, String) {
    let text = SharedText::new(CosmicText::new());
    let clock = ManualClock::new();
    let hosts = Hosts::new(Box::new(text.clone()), Box::new(FileNetwork::new()), Box::new(clock.clone()), Box::new(TestEntropy::new()));
    let mut page = Page::new(hosts, Viewport { width: 800.0, height: 513.0, device_pixel_ratio: 1.0 });
    load_page(&mut page, &std::fs::read_to_string(path).unwrap(), &format!("file://{}", path.display()));
    for _ in 0..50 {
        if page.eval("document.getElementById('out') ? 'yes' : ''").is_ok_and(|v| v == "yes") {
            break;
        }
        clock.advance(20.0);
        page.pump();
    }
    let mut read = |script: &str| page.eval(script).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    (read("document.getElementById('out').textContent"), read("samples.join('\\n')"))
}

/// The lines with the results in the place of `^NAME`.
fn expand(text: &str) -> Vec<(String, String)> {
    let mut seen: HashMap<String, String> = HashMap::new();
    text.lines()
        .map(|line| {
            let (name, results) = line.split_once(": ").unwrap_or((line, ""));
            let results = results.strip_prefix('^').map_or(results.to_string(), |other| seen[other].clone());
            seen.insert(name.to_string(), results.clone());
            (name.to_string(), results)
        })
        .collect()
}

/// True if the texts are equal, and each number is near the other one: the engines round in different ways.
fn same(a: &str, b: &str) -> bool {
    fn number(s: &str) -> Option<(f64, &str)> {
        let digits = s.find(|c: char| !matches!(c, '0'..='9' | '.' | '-')).unwrap_or(s.len());
        Some((s[..digits].parse().ok()?, &s[digits..]))
    }
    let words = |s: &str| -> Vec<String> { s.split([',', ' ', '(', ')']).map(str::to_string).collect() };
    let (a, b) = (words(a), words(b));
    let near = |a: &str, b: &str| number(a).zip(number(b)).is_some_and(|((a, u), (b, v))| u == v && (a - b).abs() <= 0.002 + a.abs() * 2e-6);
    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a == b || near(a, b))
}

/// The differences of a page: the name and the value, and the two answers.
fn differences(dir: &Path, page: &str, out: &mut BTreeMap<(String, String), String>) {
    let chrome = std::fs::read_to_string(dir.join(page).with_extension("txt")).unwrap();
    let (gloria, samples) = survey(&dir.join(page).with_extension("html"));
    let mut note = |name: &str, value: &str, a: &str, b: &str| {
        if !same(a, b) {
            out.insert((name.to_string(), value.to_string()), format!("{name}: {value}\n  Chrome {a}\n  Gloria {b}"));
        }
    };
    if page == "names" {
        let name = |l: &str| l.split([' ', ':']).next().unwrap().to_string();
        let map = |s: &str| -> BTreeMap<String, String> { s.lines().map(|l| (name(l), l.to_string())).collect() };
        let (chrome, gloria) = (map(&chrome), map(&gloria));
        for name in chrome.keys().chain(gloria.keys()).collect::<BTreeSet<_>>() {
            let text = |m: &BTreeMap<String, String>| m.get(name).map_or("(not known)".to_string(), String::clone);
            let kind = if chrome.contains_key(name) && gloria.contains_key(name) { "names" } else { "missing" };
            note(kind, name, &text(&chrome), &text(&gloria));
        }
    } else if page == "rules" {
        let (a, b): (Vec<_>, Vec<_>) = (chrome.lines().collect(), gloria.lines().collect());
        assert_eq!(a.len(), b.len(), "the number of lines of {page}");
        for (a, b) in a.iter().zip(b) {
            let (sample, answer) = a.rsplit_once(" : ").unwrap();
            let (sample, answer) = if b.starts_with(&format!("{sample} : ")) { (sample, answer) } else { a.split_once(" : ").unwrap() };
            note("rules", sample, answer, &b[sample.len() + 3..]);
        }
    } else {
        let (a, b) = (expand(&chrome), expand(&gloria));
        assert_eq!(a.len(), b.len(), "the number of lines of {page}");
        for (((name, a), (_, b)), values) in a.iter().zip(&b).zip(samples.lines()) {
            let parts = |s: &str| -> Vec<String> { s.split(BAR).map(str::to_string).collect() };
            let (a, b, values) = (parts(a), parts(b), parts(values));
            assert!(a.len() == b.len() && a.len() == values.len(), "the number of results of {name}");
            for ((a, b), value) in a.iter().zip(&b).zip(&values) {
                note(name, value, a, b);
            }
        }
    }
}

/// The accepted differences. A line is `name name: value ¦ value`, and the value `*` is each value of the name. A line
/// that starts with `#` is the reason for the lines after it.
fn accepted(text: &str) -> Vec<(String, String)> {
    let lines = text.lines().filter(|l| !l.is_empty() && !l.starts_with('#'));
    let pairs = lines.flat_map(|line| {
        let (names, values) = line.split_once(": ").unwrap_or_else(|| panic!("no value in {line}"));
        names.split(' ').flat_map(move |n| values.split(BAR).map(move |v| (n.to_string(), v.to_string())))
    });
    pairs.collect()
}

#[test]
fn the_values_of_css_have_the_answers_of_chrome() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/chrome/survey");
    let mut found = BTreeMap::new();
    for page in ["properties", "values", "rules", "names"] {
        differences(&dir, page, &mut found);
    }
    let only = std::env::var("SURVEY").ok();
    let mut gone = Vec::new();
    for (name, value) in accepted(&std::fs::read_to_string(dir.join("accepted.txt")).unwrap()) {
        let before = found.len();
        if value == "*" {
            found.retain(|(n, _), _| *n != name);
        } else {
            found.remove(&(name.clone(), value.clone()));
        }
        if found.len() == before {
            gone.push(format!("{name}: {value}"));
        }
    }
    if let Some(names) = only {
        found.retain(|(n, _), _| names.split(',').any(|o| o == n));
    }
    let list: Vec<String> = found.into_values().collect();
    assert!(list.is_empty(), "{} values differ:\n{}", list.len(), list.join("\n"));
    assert!(gone.is_empty(), "{} accepted differences are gone; take them out of accepted.txt:\n{}", gone.len(), gone.join("\n"));
}
