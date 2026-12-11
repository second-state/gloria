//! Check the regular expression parser with the regular expression literals of Test262.
//!
//! Usage: `cargo run --release -p gloria-js --example regexp262 -- [Test262 directory] [--all]`
//!
//! The JS parser finds the literals. It does not check the patterns. This program gives each literal to `Regex::new`.
//!
//! Rules:
//! - Skip `_FIXTURE` files and files with `flags: [module]`.
//! - A file under `test/language/literals/regexp/` or `test/built-ins/RegExp/` with `negative: phase: parse`:
//!   the JS parser must reject the file, or `Regex::new` must return `Syntax` for one literal.
//! - A file without `negative:` that the JS parser accepts: `Regex::new` must accept each literal.
//! - `Unsupported` is always a failure.
//!
//! The exit code is 1 if a check fails.

use gloria_js::parser::{parse_script, ParseError};
use gloria_js::regexp::{Flags, Regex, RegexError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|e| e == "js") && !p.to_string_lossy().contains("_FIXTURE") {
            out.push(p);
        }
    }
}

/// Read a list of numbers `1, 2, 3]` from the debug text. Return the numbers and the text after `]`.
fn numbers(text: &str) -> Option<(Vec<u16>, &str)> {
    let end = text.find(']')?;
    let list = text[..end].split(',').filter_map(|n| n.trim().parse().ok()).collect();
    Some((list, &text[end + 1..]))
}

/// All regular expression literals of a syntax tree, as (pattern, flags).
/// The syntax tree has no visitor. Its debug text shows each literal as `Regex { pattern: [..], flags: [..] }`.
/// Strings are lists of numbers and names are quoted, thus no other node can give this text.
fn literals(debug: &str) -> Vec<(Vec<u16>, Vec<u16>)> {
    let mut out = Vec::new();
    let mut rest = debug;
    while let Some(i) = rest.find("Regex { pattern: [") {
        rest = &rest[i + "Regex { pattern: [".len()..];
        let Some((pattern, after)) = numbers(rest) else { break };
        let Some(after) = after.strip_prefix(", flags: [") else { continue };
        let Some((flags, after)) = numbers(after) else { break };
        out.push((pattern, flags));
        rest = after;
    }
    out
}

fn show(pattern: &[u16], flags: &[u16]) -> String {
    format!("/{}/{}", String::from_utf16_lossy(pattern), String::from_utf16_lossy(flags))
}

#[derive(Default)]
struct Tally {
    /// Negative tests: [under `language/literals/regexp`, under `built-ins/RegExp`].
    negative: [usize; 2],
    rejected_by_js_parser: [usize; 2],
    rejected_by_regex: [usize; 2],
    /// Positive files that the JS parser accepts, and their literals.
    files: usize,
    literals: usize,
    accepted: usize,
    /// Files that the JS parser does not accept. The program cannot find their literals.
    not_parsed: usize,
    fails: Vec<String>,
}

fn run_file(root: &Path, path: &Path, tally: &Mutex<Tally>) {
    let Ok(src) = std::fs::read_to_string(path) else {
        return;
    };
    let meta = match (src.find("/*---"), src.find("---*/")) {
        (Some(a), Some(b)) if a < b => &src[a + 5..b],
        _ => "",
    };
    if meta.contains("module") && meta.lines().any(|l| l.trim_start().starts_with("flags:") && l.contains("module")) {
        return;
    }
    let name = path.strip_prefix(root).unwrap_or(path).to_string_lossy().to_string();
    let negative = meta.contains("negative:");
    let negative_regexp = negative
        && meta.contains("phase: parse")
        && meta.contains("type: SyntaxError")
        && (name.starts_with("test/language/literals/regexp/") || name.starts_with("test/built-ins/RegExp/"));
    if negative && !negative_regexp {
        return;
    }
    let parsed = std::panic::catch_unwind(|| parse_script(&src, false).map(|p| literals(&format!("{p:?}"))));
    let mut results = Vec::new();
    let parse_error = match parsed {
        Ok(Ok(list)) => {
            for (pattern, flags) in list {
                let r = match Flags::parse(&flags) {
                    Ok(f) => std::panic::catch_unwind(|| Regex::new(&pattern, f).map(|_| ()))
                        .unwrap_or_else(|_| Err(RegexError::Unsupported("the regular expression parser panicked".into()))),
                    Err(e) => Err(RegexError::Syntax(e)),
                };
                results.push((show(&pattern, &flags), r));
            }
            None
        }
        Ok(Err(ParseError::Syntax { .. })) => Some(true),
        Ok(Err(ParseError::Unsupported(_))) | Err(_) => Some(false),
    };
    let mut t = tally.lock().unwrap_or_else(|e| e.into_inner());
    if negative_regexp {
        let class = usize::from(name.starts_with("test/built-ins/"));
        t.negative[class] += 1;
        match parse_error {
            Some(true) => t.rejected_by_js_parser[class] += 1,
            Some(false) => t.fails.push(format!("{name}: the JS parser cannot parse the file")),
            None => {
                if let Some((lit, _)) = results.iter().find(|(_, r)| matches!(r, Err(RegexError::Unsupported(_)))) {
                    t.fails.push(format!("{name}: {lit}: unsupported"));
                } else if results.iter().any(|(_, r)| matches!(r, Err(RegexError::Syntax(_)))) {
                    t.rejected_by_regex[class] += 1;
                } else {
                    let all: Vec<&str> = results.iter().map(|(l, _)| l.as_str()).collect();
                    t.fails.push(format!("{name}: must be a syntax error, but all literals were accepted: {}", all.join(" ")));
                }
            }
        }
        return;
    }
    if parse_error.is_some() {
        t.not_parsed += 1;
        return;
    }
    t.files += 1;
    for (lit, r) in results {
        t.literals += 1;
        match r {
            Ok(()) => t.accepted += 1,
            Err(e) => t.fails.push(format!("{name}: {lit}: {e:?}")),
        }
    }
}

fn main() {
    let mut root = PathBuf::from("vendor/test262");
    let mut show_all = false;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--all" => show_all = true,
            _ => root = PathBuf::from(a),
        }
    }
    // Do not print the stack on a panic. The result records it.
    std::panic::set_hook(Box::new(|_| {}));
    let mut files = Vec::new();
    walk(&root.join("test"), &mut files);
    if files.is_empty() {
        eprintln!("no test files found: {}", root.display());
        std::process::exit(2);
    }
    let tally = Mutex::new(Tally::default());
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    std::thread::scope(|s| {
        for _ in 0..threads {
            // The debug text of a deep syntax tree needs a large stack.
            let worker = std::thread::Builder::new().stack_size(256 << 20);
            let spawned = worker.spawn_scoped(s, || {
                gloria_js::guard::set_stack_budget(255 << 20);
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    run_file(&root, path, &tally);
                }
            });
            if let Err(e) = spawned {
                eprintln!("cannot start a thread: {e}");
            }
        }
    });
    let mut t = tally.into_inner().unwrap_or_else(|e| e.into_inner());
    for (class, title) in ["language/literals/regexp", "built-ins/RegExp"].iter().enumerate() {
        println!(
            "negative tests in {title}: {}/{} rejected ({} by the JS parser, {} by Regex::new)",
            t.rejected_by_js_parser[class] + t.rejected_by_regex[class],
            t.negative[class],
            t.rejected_by_js_parser[class],
            t.rejected_by_regex[class]
        );
    }
    println!("literals of positive files: {}/{} accepted, in {} files", t.accepted, t.literals, t.files);
    println!("files that the JS parser does not accept (not checked): {}", t.not_parsed);
    t.fails.sort();
    let limit = if show_all { usize::MAX } else { 60 };
    for f in t.fails.iter().take(limit) {
        println!("  FAIL: {f}");
    }
    if t.fails.len() > limit {
        println!("  ... {} more not shown (add --all to show all)", t.fails.len() - limit);
    }
    if !t.fails.is_empty() {
        std::process::exit(1);
    }
}
