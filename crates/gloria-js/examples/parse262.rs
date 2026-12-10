//! Check the parser with Test262. Parse only, do not run.
//!
//! Usage: `cargo run --release -p gloria-js --example parse262 -- [Test262 directory] [--all] [--filter substring]`
//!
//! Rules:
//! - Skip `_FIXTURE` files and files with `flags: [module]`.
//! - A file with `negative: phase: parse` in its metadata: `parse_script` must return `Syntax`.
//! - Other files: `parse_script` must return `Ok`.
//! - Put `"use strict";` before a file with `onlyStrict`. Try both modes for a file without a strict flag.

use gloria_js::parser::{parse_script, ParseError};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

struct Meta {
    negative_parse: bool,
    module: bool,
    only_strict: bool,
    no_strict: bool,
    raw: bool,
    features: Vec<String>,
}

/// Read a `key: [a, b]` list or a multi-line `key:\n  - a` list.
fn yaml_list(meta: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = meta.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim_start().strip_prefix(key) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(':') else {
            continue;
        };
        let rest = rest.trim();
        if let Some(inner) = rest.strip_prefix('[') {
            let mut inner = inner.to_string();
            // A list can continue on more lines.
            while !inner.contains(']') {
                match lines.next() {
                    Some(l) => inner.push_str(l),
                    None => break,
                }
            }
            let inner = inner.split(']').next().unwrap_or("");
            out.extend(
                inner
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
            );
        } else {
            for l in lines.by_ref() {
                match l.trim().strip_prefix("- ") {
                    Some(item) => out.push(item.trim().to_string()),
                    None => break,
                }
            }
        }
        break;
    }
    out
}

fn read_meta(src: &str) -> Meta {
    let meta = match (src.find("/*---"), src.find("---*/")) {
        (Some(a), Some(b)) if a < b => &src[a + 5..b],
        _ => "",
    };
    let flags = yaml_list(meta, "flags");
    let has = |f: &str| flags.iter().any(|x| x == f);
    let mut negative_parse = false;
    if let Some(i) = meta.find("negative:") {
        // Find `phase: parse` in the indented lines below `negative:`.
        for l in meta[i..].lines().skip(1) {
            if !l.starts_with(' ') {
                break;
            }
            if l.trim() == "phase: parse" {
                negative_parse = true;
            }
        }
    }
    Meta {
        negative_parse,
        module: has("module"),
        only_strict: has("onlyStrict"),
        no_strict: has("noStrict"),
        raw: has("raw"),
        features: yaml_list(meta, "features"),
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|e| e == "js")
            && !p.to_string_lossy().contains("_FIXTURE")
        {
            out.push(p);
        }
    }
}

/// The feature names of proposals after ES2025.
const LATER: [&str; 5] = [
    "source-phase-imports",
    "source-phase-imports-module-source",
    "import-defer",
    "explicit-resource-management",
    "decorators",
];

#[derive(Default)]
struct Tally {
    total: usize,
    pass: usize,
    /// Count only files that are in ES2025.
    core_total: usize,
    core_pass: usize,
    /// The files that fail, and the causes.
    fails: Vec<(String, String)>,
}

/// Run one file. `None` means skip. If not, return (is a negative test, cause of failure, features).
fn run_file(path: &Path) -> Option<(bool, Option<String>, Vec<String>)> {
    let src = std::fs::read_to_string(path).ok()?;
    let meta = read_meta(&src);
    if meta.module {
        return None;
    }
    let mut modes = Vec::new();
    if meta.raw || meta.no_strict {
        modes.push(false);
    } else if meta.only_strict {
        modes.push(true);
    } else {
        modes.push(false);
        modes.push(true);
    }
    let mut fail = None;
    for strict in modes {
        let text = if strict {
            format!("\"use strict\";\n{src}")
        } else {
            src.clone()
        };
        let r = std::panic::catch_unwind(|| parse_script(&text, false).map(|_| ()));
        let mode = if strict { "strict" } else { "sloppy" };
        let problem = match (r, meta.negative_parse) {
            (Err(_), _) => Some("the parser panicked".to_string()),
            (Ok(Err(ParseError::Syntax { .. })), true) => None,
            (Ok(Ok(())), false) => None,
            (Ok(Ok(())), true) => {
                Some("must be a syntax error, but the parse was successful".to_string())
            }
            (Ok(Err(ParseError::Unsupported(m))), _) => Some(format!("unsupported: {m}")),
            (Ok(Err(ParseError::Syntax { message, pos, .. })), false) => {
                // With `"use strict";\n` added, the position moves 14 bytes.
                let pos = (pos as usize).saturating_sub(if strict { 14 } else { 0 });
                let line = src[..pos.min(src.len())].matches('\n').count() + 1;
                Some(format!("line {line}: {message}"))
            }
        };
        if let Some(p) = problem {
            fail = Some(format!("[{mode}] {p}"));
            break;
        }
    }
    Some((meta.negative_parse, fail, meta.features))
}

fn main() {
    let mut root = PathBuf::from("vendor/test262");
    let mut show_all = false;
    let mut filter: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--all" => show_all = true,
            "--filter" => filter = args.next(),
            _ => root = PathBuf::from(a),
        }
    }
    // Do not print the stack on a panic. The result records it.
    std::panic::set_hook(Box::new(|_| {}));

    let mut files = Vec::new();
    for sub in ["test/language", "test/built-ins"] {
        walk(&root.join(sub), &mut files);
    }
    if let Some(f) = &filter {
        files.retain(|p| p.to_string_lossy().contains(f.as_str()));
    }
    if files.is_empty() {
        eprintln!("no test files found: {}", root.display());
        std::process::exit(2);
    }

    // Three classes: negative tests in language, other tests in language, other tests in built-ins.
    let tallies: Mutex<[Tally; 3]> = Mutex::new(Default::default());
    let features: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(path) = files.get(i) else { break };
                let Some((negative, fail, feats)) = run_file(path) else {
                    continue;
                };
                let name = path
                    .strip_prefix(&root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .to_string();
                let builtins = name.starts_with("test/built-ins");
                if builtins && negative {
                    continue;
                }
                let class = if builtins {
                    2
                } else if negative {
                    0
                } else {
                    1
                };
                let mut t = tallies.lock().unwrap_or_else(|e| e.into_inner());
                // Proposals after ES2025: the parser reports them as unsupported.
                let later = feats.iter().any(|f| LATER.contains(&f.as_str()));
                t[class].total += 1;
                if !later {
                    t[class].core_total += 1;
                    if fail.is_none() {
                        t[class].core_pass += 1;
                    }
                }
                match fail {
                    None => t[class].pass += 1,
                    Some(why) => {
                        t[class].fails.push((name, why));
                        let mut fm = features.lock().unwrap_or_else(|e| e.into_inner());
                        for f in feats {
                            *fm.entry(f).or_default() += 1;
                        }
                    }
                }
            });
        }
    });

    let mut tallies = tallies.into_inner().unwrap_or_else(|e| e.into_inner());
    let titles = [
        "language: must be a syntax error (negative: phase: parse)",
        "language: must parse",
        "built-ins: must parse",
    ];
    for (t, title) in tallies.iter_mut().zip(titles) {
        let pct = if t.total == 0 {
            100.0
        } else {
            t.pass as f64 * 100.0 / t.total as f64
        };
        println!("{title}: {}/{} ({pct:.2}%)", t.pass, t.total);
        let pct = if t.core_total == 0 {
            100.0
        } else {
            t.core_pass as f64 * 100.0 / t.core_total as f64
        };
        println!(
            "  without proposals after ES2025: {}/{} ({pct:.2}%)",
            t.core_pass, t.core_total
        );
        t.fails.sort();
        let limit = if show_all { usize::MAX } else { 50 };
        for (name, why) in t.fails.iter().take(limit) {
            println!("  FAIL: {name}: {why}");
        }
        if t.fails.len() > limit {
            println!(
                "  ... {} more not shown (add --all to show all)",
                t.fails.len() - limit
            );
        }
    }
    let features = features.into_inner().unwrap_or_else(|e| e.into_inner());
    if !features.is_empty() {
        let mut list: Vec<_> = features.into_iter().collect();
        list.sort_by_key(|f| std::cmp::Reverse(f.1));
        println!("features of the files that fail (one file can have more than one):");
        for (f, n) in list.iter().take(30) {
            println!("  {n:5}  {f}");
        }
    }
}
