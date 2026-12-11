//! The benchmark runner. It runs each program in `benches/js` and prints the best time of N runs.
//!
//! Usage: cargo run --release -p gloria-js --example bench -- [options] [name-filter...]
//!
//!   --runs <N>     The number of runs of each program (default: 5). The table shows the best run.
//!   --dir <dir>    The directory of the programs (default: benches/js)
//!   --node         Also run each program in Node.js, with `--jitless` and with the JIT. The times are a reference.
//!                  The runner compares the result of each program with the result of Node.js.
//!   --out <file>   Also write the table to this file, in Markdown
//!   --heap-limit <BYTES>  Set the heap limit of each engine (default: no limit)
//!
//! One run is one new engine. The time includes the parser and the compiler.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::Instant;

struct Row {
    name: String,
    /// Best and worst time in milliseconds.
    best: f64,
    worst: f64,
    result: String,
}

/// Run the files in Node.js. Return the best time and the result of each file. `None` if Node.js does not run.
fn node_times(files: &[PathBuf], runs: usize, jitless: bool) -> Option<HashMap<String, (f64, String)>> {
    let mut map = HashMap::new();
    for file in files {
        let name = file.file_stem()?.to_string_lossy().into_owned();
        let (mut best, mut result) = (f64::INFINITY, String::new());
        for _ in 0..runs {
            let mut cmd = Command::new("node");
            if jitless {
                cmd.arg("--jitless");
            }
            let out = cmd.arg("benches/node-runner.js").arg(file).output().ok()?;
            if !out.status.success() {
                eprintln!("node failed: {}", String::from_utf8_lossy(&out.stderr));
                return None;
            }
            let text = String::from_utf8_lossy(&out.stdout);
            let (ms, r) = text.trim_end().split_once('\t')?;
            best = best.min(ms.parse().ok()?);
            result = r.to_string();
        }
        map.insert(name, (best, result));
    }
    Some(map)
}

fn main() -> ExitCode {
    let mut runs = 5usize;
    let mut dir = PathBuf::from("benches/js");
    let mut node = false;
    let mut out_file: Option<PathBuf> = None;
    let mut filters: Vec<String> = Vec::new();
    let mut heap_limit = 0usize;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--runs" => runs = args.next().and_then(|v| v.parse().ok()).unwrap_or(runs).max(1),
            "--dir" => dir = args.next().map(PathBuf::from).unwrap_or(dir),
            "--node" => node = true,
            "--out" => out_file = args.next().map(PathBuf::from),
            "--heap-limit" => heap_limit = args.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            _ => filters.push(a),
        }
    }
    let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
        Ok(d) => d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "js")).collect(),
        Err(e) => {
            eprintln!("cannot read {}: {e}", dir.display());
            return ExitCode::from(2);
        }
    };
    files.sort();
    files.retain(|p| filters.is_empty() || filters.iter().any(|f| p.to_string_lossy().contains(f.as_str())));

    let mut rows = Vec::new();
    let mut failed = false;
    for path in &files {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let source = std::fs::read_to_string(path).expect("cannot read a benchmark");
        let (mut best, mut worst, mut result) = (f64::INFINITY, 0.0f64, String::new());
        for _ in 0..runs {
            let mut engine = gloria_js::Engine::new();
            engine.set_heap_limit(heap_limit);
            let start = Instant::now();
            let r = engine.eval_script(&source);
            let ms = start.elapsed().as_secs_f64() * 1e3;
            best = best.min(ms);
            worst = worst.max(ms);
            result = match r {
                Ok(text) => text,
                Err(e) => {
                    failed = true;
                    format!("ERROR: {e}")
                }
            };
        }
        eprintln!("{name:<22} {best:>10.2} ms   {result}");
        rows.push(Row { name, best, worst, result });
    }

    let (jitless, jit) = if node { (node_times(&files, runs, true), node_times(&files, runs, false)) } else { (None, None) };
    let mut table = String::new();
    if jitless.is_some() {
        table.push_str("| Program | Gloria (ms) | Worst run (ms) | Node.js `--jitless` (ms) | Gloria / `--jitless` | Node.js with the JIT (ms) |\n");
        table.push_str("|---|---:|---:|---:|---:|---:|\n");
    } else {
        table.push_str("| Program | Gloria (ms) | Worst run (ms) |\n|---|---:|---:|\n");
    }
    let (mut log_sum, mut count) = (0.0f64, 0u32);
    for r in &rows {
        table.push_str(&format!("| {} | {:.1} | {:.1} |", r.name, r.best, r.worst));
        if let Some(j) = &jitless {
            match j.get(&r.name) {
                Some((ms, result)) => {
                    if *result != r.result {
                        failed = true;
                        eprintln!("{}: the result is different from Node.js: {} and {}", r.name, r.result, result);
                    }
                    let ratio = r.best / ms;
                    log_sum += ratio.ln();
                    count += 1;
                    let with_jit = jit.as_ref().and_then(|m| m.get(&r.name)).map_or(String::from("-"), |(ms, _)| format!("{ms:.1}"));
                    table.push_str(&format!(" {ms:.1} | {ratio:.2} | {with_jit} |"));
                }
                None => table.push_str(" - | - | - |"),
            }
        }
        table.push('\n');
    }
    if count > 0 {
        table.push_str(&format!("\nGeometric mean of Gloria / `--jitless`: {:.2}\n", (log_sum / count as f64).exp()));
    }
    println!("{table}");
    if let Some(p) = out_file {
        if let Err(e) = std::fs::write(&p, &table) {
            eprintln!("cannot write {}: {e}", p.display());
            return ExitCode::from(2);
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
