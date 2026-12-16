//! The survey of the interfaces against Chrome: `interfaces/survey.js` writes each global name, each member of each
//! interface, and each reflected attribute of each element. `interfaces/chrome.txt` has the text of Chrome
//! (`interfaces/chrome.py` writes it), and `interfaces/accepted.txt` has the differences that stay, with their reasons.
//!
//! `SURVEY_OUT=DIR` writes the text of Gloria to the files of the directory.

mod common;
mod workers;

use std::collections::{BTreeMap, BTreeSet};

const SURVEY: &str = include_str!("interfaces/survey.js");
const CHROME: &str = include_str!("interfaces/chrome.txt");
const ACCEPTED: &str = include_str!("interfaces/accepted.txt");

fn surveys() -> [(&'static str, String); 4] {
    let page = |url: &str, call: &str| {
        let mut h = common::empty();
        h.page.load_html("<!doctype html><meta charset=utf-8><body></body>", url);
        h.settle();
        h.page.eval(&format!("{SURVEY}\n{call}")).unwrap_or_else(|e| panic!("{call}: {e}"))
    };
    let mut h = common::empty();
    h.net.respond("GET", "http://localhost/w.js", workers::script(&format!("{SURVEY}\npostMessage(surveyInterfaces());")));
    h.page.load_html("<!doctype html><script>const w = new Worker('/w.js'); w.onmessage = (e) => { globalThis.surveyed = e.data; };</script>", "http://localhost/");
    for _ in 0..200 {
        h.clock.advance(20.0);
        h.page.pump();
    }
    [
        ("page", page("http://localhost/", "surveyInterfaces()")),
        ("elements", page("http://localhost/", "surveyElements()")),
        ("plain", page("http://plain.test/", "surveyInterfaces()")),
        ("worker", h.page.eval("surveyed").unwrap()),
    ]
}

/// An interface or an element: the text before its members, and each member by its name. `None`: only the name is known.
type Entry<'a> = Option<(&'a str, BTreeMap<String, &'a str>)>;

/// The name and the entry of a line of the survey.
fn entry(line: &str, element: bool) -> (String, Entry<'_>) {
    let parts: Vec<&str> = line.split(if element { " | " } else { " |" }).collect();
    let mut words = parts[0].split(' ');
    let first = words.next().unwrap();
    let name = match element {
        true => format!("{first}.{}", words.next().unwrap()),
        false if first.starts_with('(') => parts[0].replace(' ', "-"),
        false => first.to_string(),
    };
    let mut items = BTreeMap::new();
    for (i, part) in parts[1..].iter().enumerate() {
        let list: Vec<&str> = if element { vec![part] } else { part.split(' ').collect() };
        for item in list.into_iter().filter(|s| !s.is_empty()) {
            let end = item.find(['(', ':', '=', '!']).unwrap_or(item.len());
            let place = if parts.len() == 3 && !element && i == 0 { "static." } else { "" };
            items.insert(format!("{place}{}", &item[..end]), item);
        }
    }
    (name, Some((parts[0], items)))
}

fn entries(text: &str, element: bool) -> BTreeMap<String, Entry<'_>> {
    text.lines().filter(|l| !l.is_empty()).map(|l| entry(l, element)).collect()
}

/// The surveys of `chrome.txt`.
fn chrome() -> BTreeMap<&'static str, BTreeMap<String, Entry<'static>>> {
    let mut all: BTreeMap<&str, BTreeMap<String, Entry>> = BTreeMap::new();
    for text in CHROME.split("\n[").map(|t| t.trim_start_matches('[')) {
        let (survey, lines) = text.split_once("]\n").unwrap();
        let mut found = BTreeMap::new();
        for line in lines.lines().filter(|l| !l.is_empty()) {
            if let Some(names) = line.strip_prefix("(names) | ") {
                found.extend(names.split(' ').map(|n| (n.to_string(), None)));
            } else if let Some(names) = line.strip_prefix("(same) | ") {
                found.extend(names.split(' ').map(|n| (n.to_string(), all["page"][n].clone())));
            } else {
                let (name, e) = entry(line, survey == "elements");
                found.insert(name, e);
            }
        }
        all.insert(survey, found);
    }
    all
}

/// The differences: the kind (`missing`, `extra`, `-`, `+`, `~`, `!`), the interface, and the member.
fn differences(chrome: &BTreeMap<String, Entry>, gloria: &BTreeMap<String, Entry>) -> Vec<(&'static str, String, String)> {
    let mut out = Vec::new();
    for (name, c) in chrome {
        let Some(g) = gloria.get(name) else {
            out.push(("missing", name.clone(), String::new()));
            continue;
        };
        let (Some((head, of_chrome)), Some((own_head, of_gloria))) = (c, g) else {
            out.push(("not missing (remove it from accepted.txt and run chrome.py):", name.clone(), String::new()));
            continue;
        };
        if head != own_head {
            out.push(("!", name.clone(), String::new()));
        }
        for (item, text) in of_chrome {
            match of_gloria.get(item) {
                None => out.push(("-", name.clone(), item.clone())),
                Some(t) if t != text => out.push(("~", name.clone(), item.clone())),
                Some(_) => {}
            }
        }
        out.extend(of_gloria.keys().filter(|k| !of_chrome.contains_key(*k)).map(|k| ("+", name.clone(), k.clone())));
    }
    out.extend(gloria.keys().filter(|n| !chrome.contains_key(*n)).map(|n| ("extra", n.clone(), String::new())));
    out
}

#[test]
fn the_interfaces_are_those_of_chrome() {
    let all = surveys();
    if let Ok(dir) = std::env::var("SURVEY_OUT") {
        for (name, text) in &all {
            std::fs::write(format!("{dir}/{name}.txt"), format!("{text}\n")).unwrap();
        }
    }
    // An accepted difference: the kind, the interface (a name that ends with `*` is the start of the name), and the member.
    let mut accepted: BTreeSet<(&str, &str, &str)> = BTreeSet::new();
    for line in ACCEPTED.lines().filter(|l| !l.is_empty() && !l.starts_with(['#', '/'])) {
        let mut words = line.split(' ');
        let kind = words.next().unwrap();
        if matches!(kind, "missing" | "missing-in-worker" | "extra") {
            accepted.extend(words.map(|name| (kind, name, "")));
            continue;
        }
        let name = words.next().unwrap();
        let items: Vec<&str> = words.collect();
        assert!(kind == "!" || !items.is_empty(), "a line without a member: {line}");
        accepted.extend(if items.is_empty() { vec![(kind, name, "")] } else { items.into_iter().map(|i| (kind, name, i)).collect() });
    }
    let chrome = chrome();
    let mut unexpected = Vec::new();
    let mut used: BTreeSet<&(&str, &str, &str)> = BTreeSet::new();
    for (survey, text) in &all {
        for (kind, name, item) in differences(&chrome[survey], &entries(text, *survey == "elements")) {
            let rules: Vec<_> = accepted.iter().filter(|(k, n, i)| (*k == kind || *k == "missing-in-worker" && kind == "missing" && *survey == "worker") && *i == item && n.strip_suffix('*').map_or(*n == name, |start| name.starts_with(start))).collect();
            if rules.is_empty() {
                unexpected.push(format!("{survey}: {kind} {name} {item}"));
            }
            used.extend(rules);
        }
    }
    assert!(unexpected.is_empty(), "{} differences are not in accepted.txt:\n{}", unexpected.len(), unexpected.join("\n"));
    let stale: Vec<_> = accepted.iter().filter(|rule| !used.contains(rule)).collect();
    assert!(stale.is_empty(), "{} lines of accepted.txt have no difference: {stale:?}", stale.len());
}
