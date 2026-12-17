//! The tests of the WebAssembly specification, from web-platform-tests (`scripts/get-wasm-tests.sh`).
//!
//! The files of `wasm/core/js` are the core tests (`*.wast`) that the specification compiled to scripts: each module is
//! there in its binary form. `wasm/jsapi` has the tests of the JavaScript interface. The test does nothing if the files
//! are not there. Run one file and see each failure with `WASM_SPEC=name cargo test --release -p gloria-js --test
//! wasm_spec -- --nocapture`.

use std::path::{Path, PathBuf};

use gloria_js::Engine;

/// The parts of testharness.js that the core tests use.
const SMALL_HARNESS: &str = r#"
var passed = 0, failed = [];
var console = { log() {} };
function test(f, name) {
  try { f(); passed++; } catch (e) { failed.push(name + ': ' + e); }
}
function assert_true(x, message) { if (x !== true) throw new Error(message); }
function assert_equals(x, y, message) { if (!Object.is(x, y)) throw new Error(message || `expected ${y}, got ${x}`); }
"#;

/// Changes of the harness. A module that does not compile must not end the file: it is one test that fails, and each
/// test of its functions fails too. The small modules around a vector test declare imports with the types of the GC
/// proposal and do not use them: they get `externref` in these places.
const PATCH: &str = r#"
const compile_module = module;
module = function (bytes, source, valid = true) {
  if (source === 'wrapper') bytes = bytes.replace('\x60\x01\x7f\x01\x6e\x60\x02\x6d\x6d\x01\x7f', '\x60\x01\x7f\x01\x6f\x60\x02\x6f\x6f\x01\x7f');
  try {
    return compile_module(bytes, source, valid);
  } catch (e) {
    if (!valid) throw e;
    failed.push(`${source}: ${e.message}`);
    return { source, missing: e };
  }
};
const make_instance = instance;
instance = (m, ...rest) => m.missing ? ErrorResult(m.missing) : make_instance(m, ...rest);
"#;

/// The host functions that testharness.js needs in a shell.
const SHELL: &str = r#"
var self = globalThis;
var console = { log() {} };
var passed = 0, failed = [];
var timers = [];
function setTimeout(f, ms, ...args) { timers.push([ms || 0, timers.length, f, args]); return timers.length; }
function clearTimeout() {}
function run_timer() {
  const next = timers.filter(t => t[0] < 1000).sort((a, b) => a[0] - b[0] || a[1] - b[1])[0];
  if (!next) return false;
  timers.splice(timers.indexOf(next), 1);
  next[2](...next[3]);
  return true;
}
"#;

const RESULTS: &str = r#"
setup({ explicit_done: true });
add_completion_callback((tests, status) => {
  for (const t of tests) if (t.status === 0) passed++; else failed.push(t.name + ': ' + t.message);
  if (status.status !== 0) failed.push('harness: ' + status.message);
});
"#;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/wpt")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The number of tests that passed, and the messages of the others.
fn results(engine: &mut Engine) -> (usize, Vec<String>) {
    let passed = engine.eval_script("String(passed)").expect("the number of passed tests").parse().expect("a number");
    let failed = engine.eval_script("failed.map(f => String(f).slice(0, 400).replaceAll('\\n', ' ')).join('\\n')").expect("the failed tests");
    (passed, failed.lines().map(str::to_string).collect())
}

fn engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_step_limit(4_000_000_000);
    engine.set_heap_limit(1 << 30);
    engine
}

fn run_core(path: &Path, harness: &str) -> (usize, Vec<String>) {
    let mut engine = engine();
    engine.eval_script(SMALL_HARNESS).expect("the small harness");
    engine.eval_script(harness).expect("the harness");
    engine.eval_script(PATCH).expect("the changes of the harness");
    let error = engine.eval_script(&read(path)).err().map(|e| format!("the file ended: {e:?}"));
    let (passed, mut failed) = results(&mut engine);
    failed.extend(error);
    (passed, failed)
}

/// The source of a script that a test names, with a path from the root or from the directory of the test.
fn script_of(root: &Path, test: &Path, name: &str) -> Option<String> {
    let path = match name.strip_prefix('/') {
        Some(name) => root.join(name),
        None => test.parent().expect("a directory").join(name),
    };
    std::fs::read_to_string(path).ok()
}

fn run_api(root: &Path, path: &Path) -> (usize, Vec<String>) {
    let mut engine = engine();
    let source = read(path);
    engine.eval_script(SHELL).expect("the shell");
    let mut scripts = vec![read(&root.join("resources/testharness.js")), RESULTS.to_string()];
    for name in source.lines().filter_map(|l| l.strip_prefix("// META: script=")) {
        match script_of(root, path, name.trim_ascii()) {
            Some(text) => scripts.push(text),
            None => return (0, vec![format!("{name} is not in the checkout")]),
        }
    }
    scripts.push(source);
    scripts.push("done();".into());
    let mut error = None;
    for s in scripts {
        if let Err(e) = engine.eval_script(&s).map(|_| ()).and_then(|()| engine.run_jobs()) {
            error.get_or_insert(format!("the file ended: {e:?}"));
        }
    }
    for _ in 0..100_000 {
        let more = engine.eval_script("String(run_timer())").ok().as_deref() == Some("true");
        if let Err(e) = engine.run_jobs() {
            error.get_or_insert(format!("a job ended: {e:?}"));
        }
        if !more {
            break;
        }
    }
    let (passed, mut failed) = results(&mut engine);
    failed.extend(error);
    if passed + failed.len() == 0 {
        failed.push("no result".into());
    }
    (passed, failed)
}

fn files(dir: &Path, end: &str, out: &mut Vec<PathBuf>) {
    let mut list: Vec<_> = std::fs::read_dir(dir).expect("a directory").map(|e| e.expect("an entry").path()).collect();
    list.sort();
    for p in list {
        if p.is_dir() {
            files(&p, end, out);
        } else if p.to_string_lossy().ends_with(end) {
            out.push(p);
        }
    }
}

/// Run the files below `dir` in threads, and print the numbers of each group. `known` has the number of the tests that
/// fail in a group because Gloria does not implement the proposal, or because it does the same as Chrome.
fn run_all(dir: &str, end: &str, run: impl Fn(&Path) -> (usize, Vec<String>) + Sync, known: &[(&str, usize)]) {
    let dir = root().join(dir);
    if !dir.is_dir() {
        eprintln!("{} is not there: run scripts/get-wasm-tests.sh", dir.display());
        return;
    }
    let only = std::env::var("WASM_SPEC").ok();
    let mut list = Vec::new();
    files(&dir, end, &mut list);
    list.retain(|p| only.as_ref().is_none_or(|o| p.to_string_lossy().contains(o.as_str())));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..8 {
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn_scoped(s, || loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(p) = list.get(i) else { break };
                    let r = run(p);
                    done.lock().expect("the results").push((i, r));
                })
                .expect("a thread");
        }
    });
    let mut done = done.into_inner().expect("the results");
    done.sort_by_key(|d| d.0);
    let mut groups: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for (i, (passed, failed)) in done {
        let name = list[i].strip_prefix(&dir).expect("a file of the directory").to_string_lossy().into_owned();
        let group = name.split_once('/').map_or("(top)", |x| x.0).to_string();
        let g = groups.entry(group).or_default();
        g.0 += passed;
        g.1 += failed.len();
        if !failed.is_empty() {
            println!("{name}: {passed} passed, {} failed", failed.len());
            let most = if only.is_some() { 1000 } else { 1 };
            failed.iter().take(most).for_each(|f| println!("    {f}"));
        }
    }
    let mut wrong = Vec::new();
    for (name, (passed, failed)) in &groups {
        println!("{name:24} {passed:6} of {:6}", passed + failed);
        let most = known.iter().find(|k| k.0 == name).map_or(0, |k| k.1);
        if *failed > most {
            wrong.push(format!("{name}: {failed} tests fail, and {most} are known"));
        }
    }
    assert!(only.is_some() || wrong.is_empty(), "{wrong:?}");
}

#[test]
fn core() {
    let harness = root().join("wasm/core/js/harness/sync_index.js");
    let harness = std::fs::read_to_string(harness).unwrap_or_default();
    // Memory64 is not implemented: without this table, the harness can run the other tests.
    let harness: String = harness.lines().filter(|l| !l.trim_ascii_start().starts_with("table64:")).flat_map(|l| [l, "\n"]).collect();
    // The other proposals are done. The GC proposal has the typed references, which many files use for some modules.
    // `table.wast` has a table that is larger than the limit of the JavaScript interface.
    let known = [("(top)", 546), ("bulk-memory", 3), ("exceptions", 21), ("gc", 741), ("memory64", 2062)];
    run_all("wasm/core/js", ".wast.js", |p| run_core(p, &harness), &known);
}

#[test]
fn api() {
    let root = root();
    // Not implemented: the GC proposal, the JavaScript string builtins, the suspension of a stack (`jspi`), the import of
    // a module with `import`, the type reflection (`type`, `WebAssembly.Function`, `minimum`), and shared memories.
    let known = [
        ("(top)", 1),
        ("custom-descriptors", 2),
        ("esm-integration", 39),
        ("exception", 3),
        ("function", 16),
        ("gc", 3),
        ("global", 13),
        ("js-string", 36),
        ("jspi", 20),
        ("memory", 16),
        ("module", 3),
        ("table", 7),
        ("tag", 3),
    ];
    run_all("wasm/jsapi", ".any.js", |p| run_api(&root, p), &known);
}
