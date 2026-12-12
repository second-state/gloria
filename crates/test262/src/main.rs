//! The test runner: it runs Test262 and writes a report. The rules are in INTERPRETING.md of Test262.

mod metadata;
mod report;
mod run;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gloria_js::{Engine, ModuleData};

use report::Record;

const HELP: &str = "\
Run Test262 and write a report.

Usage: test262 [options] [path-filter...]

Path filter: a part of the path relative to test/, for example language/expressions. You can give more than one.

Options:
  --test262 <dir>      The Test262 directory (default: vendor/test262)
  --jobs <N>           Number of threads (default: the number of CPUs)
  --step-limit <N>     Step limit for each test (default: 50000000)
  --heap-limit <BYTES> Heap limit for each engine (default: no limit)
  --slice <N>          Run each script and the promise jobs in slices of N steps, and continue each suspended run
                       at once. The results must be the same as without the option. Not permitted with --save.
  --depth <N>          Number of directory levels in the table (default: 2)
  --include-intl       Also run test/intl402
  --intl-only          Run only test/intl402. Use it with --save-to and --summary: the Intl results have their own files.
                       Not permitted with --save.
  --intl-temporal      Also run test/intl402/Temporal and report it separately. The totals do not change.
                       With --save, the results are in intl402-temporal.txt in the same directory.
  --include-staging    Also run test/staging
  --save               Save the results to test262-results/latest.txt and compare with the old results.
                       Not permitted with a path filter.
  --save-to <file>     Save the results to this file and compare with the old results
  --compare <file>     Compare with this results file
  --summary <file>     Also save a Markdown summary by directory
  --verbose            Print each failing test and its reason
  --help               Print this page

The exit code is 1 when a test changes from pass to fail.
";

const DEFAULT_SAVE: &str = "test262-results/latest.txt";
/// The tests of Temporal that need calendars and time zones. The option --intl-temporal reports them separately.
const INTL_TEMPORAL: &str = "intl402/Temporal/";
/// The stack of each thread. It is large so that deep engine recursion does not overflow.
const STACK_SIZE: usize = 256 << 20;

struct Options {
    test262: PathBuf,
    jobs: usize,
    step_limit: u64,
    heap_limit: Option<usize>,
    slice: u64,
    depth: usize,
    include_intl: bool,
    intl_only: bool,
    intl_temporal: bool,
    include_staging: bool,
    save: Option<PathBuf>,
    compare: Option<PathBuf>,
    summary: Option<PathBuf>,
    verbose: bool,
    filters: Vec<String>,
}

/// Read the command line. `Ok(None)` means the help was printed.
fn parse_args(args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        test262: PathBuf::from("vendor/test262"),
        jobs: std::thread::available_parallelism().map_or(1, |n| n.get()),
        step_limit: 50_000_000,
        heap_limit: None,
        slice: 0,
        depth: 2,
        include_intl: false,
        intl_only: false,
        intl_temporal: false,
        include_staging: false,
        save: None,
        compare: None,
        summary: None,
        verbose: false,
        filters: Vec::new(),
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let number = |text: String| text.parse::<u64>().map_err(|_| format!("the value of {arg} is not a number: {text}"));
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{HELP}");
                return Ok(None);
            }
            "--test262" => options.test262 = value()?.into(),
            "--jobs" => options.jobs = number(value()?)?.max(1) as usize,
            "--step-limit" => options.step_limit = number(value()?)?,
            "--heap-limit" => options.heap_limit = Some(number(value()?)? as usize),
            "--slice" => options.slice = number(value()?)?,
            "--depth" => options.depth = number(value()?)?.max(1) as usize,
            "--include-intl" => options.include_intl = true,
            "--intl-only" => {
                options.include_intl = true;
                options.intl_only = true;
            }
            "--intl-temporal" => options.intl_temporal = true,
            "--include-staging" => options.include_staging = true,
            "--save" => options.save = Some(DEFAULT_SAVE.into()),
            "--save-to" => options.save = Some(value()?.into()),
            "--compare" => options.compare = Some(value()?.into()),
            "--summary" => options.summary = Some(value()?.into()),
            "--verbose" => options.verbose = true,
            _ if arg.starts_with('-') => return Err(format!("unknown option: {arg}")),
            _ => options.filters.push(arg),
        }
    }
    // The default file is the baseline for the pass-to-fail check. A partial run must not replace it.
    if !options.filters.is_empty() && options.save.as_deref() == Some(Path::new(DEFAULT_SAVE)) {
        return Err("--save needs a full run. Remove the path filter, or use --save-to <file>.".into());
    }
    // The default file holds the results of the run without slices.
    if options.slice != 0 && options.save.as_deref() == Some(Path::new(DEFAULT_SAVE)) {
        return Err("--slice is not permitted with --save. Use --compare <file> or --save-to <file>.".into());
    }
    // The default file holds the results of the main run. The Intl results must not replace them.
    if options.intl_only && options.save.as_deref() == Some(Path::new(DEFAULT_SAVE)) {
        return Err("--intl-only is not permitted with --save. Use --save-to <file>.".into());
    }
    Ok(Some(options))
}

/// Find all `.js` files under a directory.
fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "js") {
            out.push(path);
        }
    }
    Ok(())
}

/// Read all files in the harness directory. The key is the path relative to harness.
fn load_harness(dir: &Path) -> Result<HashMap<String, String>, String> {
    let mut paths = Vec::new();
    collect(dir, &mut paths).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut files = HashMap::new();
    for path in paths {
        let text = fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        files.insert(relative(&path, dir), text);
    }
    Ok(files)
}

/// A relative path, separated by `/`.
fn relative(path: &Path, base: &Path) -> String {
    let rel = path.strip_prefix(base).unwrap_or(path);
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The commit hash of Test262. It is read from `.git`. No other process starts.
fn test262_commit(dir: &Path) -> String {
    let git = dir.join(".git");
    let Ok(head) = fs::read_to_string(git.join("HEAD")) else {
        return "unknown".to_string();
    };
    let head = head.trim();
    match head.strip_prefix("ref: ") {
        Some(name) => fs::read_to_string(git.join(name)).map_or(head.to_string(), |s| s.trim().to_string()),
        None => head.to_string(),
    }
}

/// The module loader of the test runner: resolve the specifier against the directory of the referrer and read the file.
fn load_module(specifier: &str, referrer: &str) -> Result<(String, ModuleData), String> {
    // INTERPRETING.md: this specifier gives a module that has a module source object.
    if specifier == "<module source>" {
        return Ok((specifier.into(), ModuleData::HostSource { class_name: "TestModuleSource".into() }));
    }
    let dir = Path::new(referrer).parent().unwrap_or(Path::new(""));
    let path = fs::canonicalize(dir.join(specifier)).map_err(|e| e.to_string())?;
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    Ok((path.to_string_lossy().into_owned(), ModuleData::Bytes(bytes)))
}

/// The result of one finished test.
enum Outcome {
    Done(Option<run::Fail>),
    /// The test needs [[CanBlock]] to be false. The host of the test runner has it true, so the test is not run.
    CanBlockSkipped,
}

fn run_file(path: &Path, harness: &HashMap<String, String>, step_limit: u64, heap_limit: Option<usize>, slice: u64) -> Outcome {
    let source = match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            let fail = run::Fail { kind: run::Kind::Harness, detail: format!("cannot read test file: {error}") };
            return Outcome::Done(Some(fail));
        }
    };
    let meta = metadata::parse(&source);
    if meta.has_flag("CanBlockIsFalse") {
        return Outcome::CanBlockSkipped;
    }
    let new_host = || {
        let mut engine = Engine::new();
        engine.set_step_limit(step_limit);
        if let Some(bytes) = heap_limit {
            engine.set_heap_limit(bytes);
        }
        engine.install_test_host();
        engine.set_module_loader(Box::new(load_module));
        engine.set_locale_data(Box::new(gloria_locale_data::Cldr));
        // The time zone rules come from the files of the operating system. The clock stays the default:
        // the system time zone is UTC, thus a result does not depend on the time zone of the machine.
        if let Some(zones) = gloria_tzif::ZoneInfo::system() {
            engine.set_time_zone_data(Box::new(zones));
        }
        engine
    };
    // The module loader gives canonical paths. A test that imports itself must get the same name.
    let name = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = name.to_string_lossy();
    if slice != 0 {
        let sliced = || {
            let mut engine = new_host();
            engine.set_slice_budget(slice);
            run::Sliced(engine)
        };
        return Outcome::Done(run::run_test(&sliced, harness, &meta, &source, &name).err());
    }
    Outcome::Done(run::run_test(&new_host, harness, &meta, &source, &name).err())
}

/// Run all tests on many threads. The results have the same order as `paths`.
fn run_all(paths: &[PathBuf], harness: &HashMap<String, String>, options: &Options) -> Vec<Outcome> {
    let next = AtomicUsize::new(0);
    // Do not write to the terminal when the engine panics. The reason comes from `catch_unwind`.
    let old_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut indexed: Vec<(usize, Outcome)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..options.jobs)
            .map(|_| {
                let work = || {
                    // The host states the stack of its thread. The engine keeps its recursion inside it.
                    gloria_js::guard::set_stack_budget(STACK_SIZE - (1 << 20));
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(index) else {
                            return done;
                        };
                        done.push((index, run_file(path, harness, options.step_limit, options.heap_limit, options.slice)));
                    }
                };
                std::thread::Builder::new().stack_size(STACK_SIZE).spawn_scoped(scope, work).expect("cannot start thread")
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().expect("thread failed")).collect()
    });
    std::panic::set_hook(old_hook);
    indexed.sort_by_key(|(index, _)| *index);
    indexed.into_iter().map(|(_, outcome)| outcome).collect()
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn real_main() -> Result<ExitCode, String> {
    let Some(options) = parse_args(std::env::args().skip(1))? else {
        return Ok(ExitCode::SUCCESS);
    };
    let test_dir = options.test262.join("test");
    if !test_dir.is_dir() {
        return Err(format!("cannot find {}. Run scripts/get-test262.sh first, or give --test262.", test_dir.display()));
    }
    let harness = load_harness(&options.test262.join("harness"))?;

    // Find the tests.
    let mut all = Vec::new();
    collect(&test_dir, &mut all).map_err(|e| format!("cannot read {}: {e}", test_dir.display()))?;
    all.sort();
    let (mut skipped_intl, mut skipped_staging) = (0, 0);
    let mut paths = Vec::new();
    let mut names = Vec::new();
    for path in all {
        let name = relative(&path, &test_dir);
        if name.contains("_FIXTURE") {
            continue;
        }
        if !options.filters.is_empty() && !options.filters.iter().any(|f| name.contains(f.as_str())) {
            continue;
        }
        if options.intl_only && !name.starts_with("intl402/") {
            continue;
        }
        // INTERPRETING.md: without ECMA-402, skip both `intl402` and `staging/intl402`.
        if !options.include_intl && (name.starts_with("intl402/") || name.starts_with("staging/intl402/")) {
            skipped_intl += 1;
            // These tests run, but they are not in the totals: the count of skipped tests stays the same.
            if options.intl_temporal && name.starts_with(INTL_TEMPORAL) {
                paths.push(path);
                names.push(name);
            }
        } else if !options.include_staging && name.starts_with("staging/") {
            skipped_staging += 1;
        } else {
            paths.push(path);
            names.push(name);
        }
    }

    // Run.
    let start = Instant::now();
    let outcomes = run_all(&paths, &harness, &options);
    let elapsed = start.elapsed();
    let mut skipped_can_block = 0;
    let mut records = Vec::new();
    let mut intl_temporal = Vec::new();
    for (path, outcome) in names.into_iter().zip(outcomes) {
        match outcome {
            Outcome::Done(fail) if !options.include_intl && path.starts_with(INTL_TEMPORAL) => intl_temporal.push(Record { path, fail }),
            Outcome::Done(fail) => records.push(Record { path, fail }),
            Outcome::CanBlockSkipped => skipped_can_block += 1,
        }
    }

    // Report.
    if options.verbose {
        for record in &records {
            if let Some(fail) = &record.fail {
                println!("fail\t{}\t{}", record.path, fail.brief());
            }
        }
        println!();
    }
    let rows = report::rows(&records, options.depth);
    print!("{}", report::table(&rows));
    let reasons = report::reason_counts(&records);
    if !reasons.is_empty() {
        println!("\nFail reasons:");
        for (kind, count) in reasons {
            println!("  {:>7}  {}", count, kind.label());
        }
    }
    let skipped = format!(
        "Skipped: intl402 {skipped_intl}, staging {skipped_staging}, CanBlockIsFalse {skipped_can_block}"
    );
    println!("\n{skipped}");
    println!("Time: {:.1} s, {} threads", elapsed.as_secs_f64(), options.jobs);
    if options.slice != 0 {
        let count = run::SUSPENSIONS.load(Ordering::Relaxed);
        println!("Slices of {} steps: the runs suspended {count} times", options.slice);
    }

    let commit = test262_commit(&options.test262);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let date = report::format_time(now);

    // Read the old results first, then save the new ones.
    let old_path = options.compare.clone().or_else(|| options.save.clone().filter(|p| p.is_file()));
    let old = match &old_path {
        Some(path) => {
            let text = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            Some(report::parse_results(&text))
        }
        None => None,
    };

    if let Some(path) = &options.save {
        let passed = records.iter().filter(|r| r.fail.is_none()).count();
        let mut header = vec![
            format!("Test262 commit: {commit}"),
            format!("Date: {date}"),
            format!("Total: {}, pass: {passed}", records.len()),
            skipped.clone(),
        ];
        if !options.filters.is_empty() {
            header.push(format!("Path filter: {}", options.filters.join(" ")));
        }
        if path.is_file() {
            let previous = path.with_file_name("previous.txt");
            fs::rename(path, &previous).map_err(|e| format!("cannot rename {}: {e}", path.display()))?;
        }
        write_file(path, &report::results_file(&records, &header))?;
        println!("Results saved to {}", path.display());
    }
    if let Some(path) = &options.summary {
        write_file(path, &report::markdown(&rows, &commit, &date, &skipped))?;
        println!("Summary saved to {}", path.display());
    }

    let mut code = ExitCode::SUCCESS;
    if options.intl_temporal && !options.include_intl {
        let passed = intl_temporal.iter().filter(|r| r.fail.is_none()).count();
        println!("\n{INTL_TEMPORAL} (not in the totals): {passed} of {} tests pass", intl_temporal.len());
        print!("{}", report::table(&report::rows(&intl_temporal, 3)));
        if let Some(path) = &options.save {
            let path = path.with_file_name("intl402-temporal.txt");
            let old = fs::read_to_string(&path).ok().map(|text| report::parse_results(&text));
            let header = [format!("Test262 commit: {commit}"), format!("Date: {date}"), format!("Total: {}, pass: {passed}", intl_temporal.len())];
            write_file(&path, &report::results_file(&intl_temporal, &header))?;
            println!("Results saved to {}", path.display());
            if let Some(old) = old {
                let comparison = report::compare(&old, &intl_temporal);
                print!("\n{}", report::comparison_text(&comparison, "the previous results of intl402/Temporal"));
                if !comparison.regressions.is_empty() {
                    code = ExitCode::FAILURE;
                }
            }
        }
    }
    if let (Some(old), Some(path)) = (old, old_path) {
        let comparison = report::compare(&old, &records);
        // After the new results are saved, the old results are in previous.txt.
        let old_name = if options.compare.is_none() { "the previous results".to_string() } else { path.display().to_string() };
        print!("\n{}", report::comparison_text(&comparison, &old_name));
        if !comparison.regressions.is_empty() {
            code = ExitCode::FAILURE;
        }
    }
    Ok(code)
}

fn main() -> ExitCode {
    match real_main() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}
