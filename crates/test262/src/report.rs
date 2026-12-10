//! The report: the table by directory, the counts of reasons, the results file, and the comparison with the previous run.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use crate::run::{Fail, Kind};

/// The result of one test. `path` is relative to `test/` and separated by `/`.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub path: String,
    pub fail: Option<Fail>,
}

/// The two states in the results file.
const PASS: &str = "pass";
const FAIL: &str = "fail";

/// One row of the table: directory, number of passes, total.
pub type Row = (String, usize, usize);

/// The directory of a path: its first `depth` directory levels.
pub fn dir_key(path: &str, depth: usize) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts.truncate(depth.max(1));
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// Count passes and totals by directory. Sorted by directory name.
pub fn rows(records: &[Record], depth: usize) -> Vec<Row> {
    let mut map: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for record in records {
        let entry = map.entry(dir_key(&record.path, depth)).or_default();
        entry.0 += record.fail.is_none() as usize;
        entry.1 += 1;
    }
    map.into_iter().map(|(dir, (pass, total))| (dir, pass, total)).collect()
}

fn total_row(rows: &[Row]) -> Row {
    let pass = rows.iter().map(|r| r.1).sum();
    let total = rows.iter().map(|r| r.2).sum();
    ("Total".to_string(), pass, total)
}

fn percent(pass: usize, total: usize) -> String {
    if total == 0 {
        "-".to_string()
    } else {
        format!("{:.1}%", pass as f64 * 100.0 / total as f64)
    }
}

/// The width of the text in terminal cells. A non-ASCII character takes two cells.
fn width(text: &str) -> usize {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// The table for the terminal. The last row is the total.
pub fn table(rows: &[Row]) -> String {
    let total = total_row(rows);
    let dir_width = rows.iter().chain([&total]).map(|r| width(&r.0)).max().unwrap_or(0).max(4);
    let mut out = String::new();
    let mut line = |dir: &str, pass: &str, total: &str, pct: &str| {
        let pad = " ".repeat(dir_width - width(dir));
        let right = |text: &str| format!("{}{text}", " ".repeat(7usize.saturating_sub(width(text))));
        let _ = writeln!(out, "{dir}{pad}  {}  {}  {}", right(pass), right(total), right(pct));
    };
    line("Dir", "Pass", "Total", "Percent");
    for (dir, pass, count) in rows.iter().chain([&total]) {
        line(dir, &pass.to_string(), &count.to_string(), &percent(*pass, *count));
    }
    out
}

/// The Markdown summary.
pub fn markdown(rows: &[Row], commit: &str, date: &str, skipped: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# Test262 summary\n");
    let _ = writeln!(out, "- Test262 commit: {commit}");
    let _ = writeln!(out, "- Date: {date}");
    let _ = writeln!(out, "- {skipped}\n");
    let _ = writeln!(out, "| Dir | Pass | Total | Percent |");
    let _ = writeln!(out, "|---|---:|---:|---:|");
    for (dir, pass, total) in rows {
        let _ = writeln!(out, "| {dir} | {pass} | {total} | {} |", percent(*pass, *total));
    }
    let (_, pass, total) = total_row(rows);
    let _ = writeln!(out, "| **Total** | **{pass}** | **{total}** | **{}** |", percent(pass, total));
    out
}

/// The number of failures for each reason. The largest count is first.
pub fn reason_counts(records: &[Record]) -> Vec<(Kind, usize)> {
    let mut map: BTreeMap<Kind, usize> = BTreeMap::new();
    for fail in records.iter().filter_map(|r| r.fail.as_ref()) {
        *map.entry(fail.kind).or_default() += 1;
    }
    let mut counts: Vec<_> = map.into_iter().collect();
    counts.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    counts
}

/// The content of the results file. `records` must already be sorted by path.
pub fn results_file(records: &[Record], header: &[String]) -> String {
    let mut out = String::new();
    for line in header {
        let _ = writeln!(out, "# {line}");
    }
    for record in records {
        match &record.fail {
            None => {
                let _ = writeln!(out, "{PASS}\t{}\t", record.path);
            }
            Some(fail) => {
                let _ = writeln!(out, "{FAIL}\t{}\t{}", record.path, fail.brief());
            }
        }
    }
    out
}

/// Read the results file. Return whether each path passed.
pub fn parse_results(text: &str) -> HashMap<String, bool> {
    let mut map = HashMap::new();
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        if let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            map.insert(path.to_string(), status == PASS);
        }
    }
    map
}

/// The result of the comparison with the previous run. It compares only the tests that ran in both runs.
#[derive(Debug, Default, PartialEq)]
pub struct Comparison {
    /// The paths that changed from pass to fail, with the current reason.
    pub regressions: Vec<(String, String)>,
    /// The number of tests that changed from fail to pass.
    pub fixed: usize,
}

pub fn compare(old: &HashMap<String, bool>, new: &[Record]) -> Comparison {
    let mut comparison = Comparison::default();
    for record in new {
        match (old.get(&record.path), &record.fail) {
            (Some(true), Some(fail)) => comparison.regressions.push((record.path.clone(), fail.brief())),
            (Some(false), None) => comparison.fixed += 1,
            _ => {}
        }
    }
    comparison
}

/// The output of the comparison.
pub fn comparison_text(comparison: &Comparison, old_name: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Compared with {old_name}:");
    let _ = writeln!(out, "  fail to pass: {}", comparison.fixed);
    let _ = writeln!(out, "  pass to fail: {}", comparison.regressions.len());
    for (path, reason) in &comparison.regressions {
        let _ = writeln!(out, "    {path}\t{reason}");
    }
    out
}

/// Convert seconds since 1970-01-01 to UTC `year-month-day hour:minute`.
pub fn format_time(secs: u64) -> String {
    // Algorithm: civil_from_days by Howard Hinnant.
    let days = secs / 86400;
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + (month <= 2) as u64;
    let rest = secs % 86400;
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", rest / 3600, rest % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(path: &str) -> Record {
        Record { path: path.into(), fail: None }
    }

    fn fail(path: &str, kind: Kind) -> Record {
        Record { path: path.into(), fail: Some(Fail { kind, detail: "x".into() }) }
    }

    fn sample() -> Vec<Record> {
        vec![
            pass("built-ins/Array/from/a.js"),
            fail("built-ins/Array/b.js", Kind::Thrown),
            fail("harness/c.js", Kind::Unsupported),
            pass("language/expressions/add/d.js"),
            fail("language/expressions/e.js", Kind::Thrown),
        ]
    }

    #[test]
    fn directory_depth() {
        assert_eq!(dir_key("built-ins/Array/from/a.js", 2), "built-ins/Array");
        assert_eq!(dir_key("built-ins/Array/from/a.js", 1), "built-ins");
        assert_eq!(dir_key("built-ins/Array/from/a.js", 9), "built-ins/Array/from");
        assert_eq!(dir_key("harness/c.js", 2), "harness");
        assert_eq!(dir_key("a.js", 2), ".");
    }

    #[test]
    fn table_by_directory() {
        let rows = rows(&sample(), 2);
        assert_eq!(
            rows,
            [
                ("built-ins/Array".to_string(), 1, 2),
                ("harness".to_string(), 0, 1),
                ("language/expressions".to_string(), 1, 2),
            ]
        );
        let text = table(&rows);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 5);
        assert!(lines[0].starts_with("Dir"));
        assert_eq!(lines[1], "built-ins/Array             1        2    50.0%");
        assert_eq!(lines[4], "Total                       2        5    40.0%");
    }

    #[test]
    fn markdown_table() {
        let text = markdown(&rows(&sample(), 1), "abc", "2026-01-01", "skipped 3");
        assert!(text.contains("| built-ins | 1 | 2 | 50.0% |"));
        assert!(text.contains("| **Total** | **2** | **5** | **40.0%** |"));
        assert!(text.contains("abc"));
    }

    #[test]
    fn reason_counts_are_sorted() {
        assert_eq!(reason_counts(&sample()), [(Kind::Thrown, 2), (Kind::Unsupported, 1)]);
    }

    #[test]
    fn results_file_round_trips() {
        let text = results_file(&sample(), &["commit: abc".to_string()]);
        assert!(text.starts_with("# commit: abc\npass\tbuilt-ins/Array/from/a.js\t\nfail\tbuilt-ins/Array/b.js\truntime error: x\n"));
        let map = parse_results(&text);
        assert_eq!(map.len(), 5);
        assert!(map["built-ins/Array/from/a.js"]);
        assert!(!map["harness/c.js"]);
    }

    #[test]
    fn comparison() {
        let old = parse_results("# header\npass\ta.js\t\npass\tb.js\t\nfail\tc.js\tx\nfail\td.js\tx\npass\tnot-run-again.js\t\n");
        let new = [pass("a.js"), fail("b.js", Kind::Panic), pass("c.js"), fail("d.js", Kind::Thrown), fail("new.js", Kind::Thrown)];
        let comparison = compare(&old, &new);
        assert_eq!(comparison.regressions, [("b.js".to_string(), "panic: x".to_string())]);
        assert_eq!(comparison.fixed, 1);
        let text = comparison_text(&comparison, "old file");
        assert!(text.contains("fail to pass: 1"));
        assert!(text.contains("    b.js\tpanic: x"));
    }

    #[test]
    fn date() {
        assert_eq!(format_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_time(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(format_time(1_796_947_199), "2026-12-10 23:59 UTC");
    }
}
