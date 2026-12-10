//! gloria-tzif: time zone data for a host of the Gloria JS engine.
//!
//! The engine has no time zone rules and does not read files. A host gives the rules through
//! `gloria_js::TimeZoneData`. This crate implements that interface with the TZif files of the operating system
//! (`/usr/share/zoneinfo`). The test runner and the `gloria` program use it. A device can use a different source.

mod tzif;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use gloria_js::{Clock, TimeZoneData, TimeZoneName};

pub use tzif::{PosixTz, Tzif};

/// The directories that can hold the time zone files of the operating system.
const SYSTEM_DIRS: [&str; 3] = ["/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo"];

/// The files and directories of a zoneinfo directory that are not time zones.
const NOT_ZONES: [&str; 6] = ["posix", "right", "posixrules", "localtime", "Factory", "Etc/Unknown"];

/// Old names and their primary identifiers in ECMA-402, when the files of the operating system do not give them.
/// The first group is described below. The second group has the names that the database links to a time zone of a
/// different country: ECMA-402 gives each of them the primary identifier of its own country.
const LEGACY_PRIMARY: [(&str, &str); 17] = [
    // The database made these names links in 2024. Some systems still have them as time zones of their own.
    ("CST6CDT", "America/Chicago"),
    ("EST", "America/Panama"),
    ("EST5EDT", "America/New_York"),
    ("HST", "Pacific/Honolulu"),
    ("MST", "America/Phoenix"),
    ("MST7MDT", "America/Denver"),
    ("PST8PDT", "America/Los_Angeles"),
    ("Africa/Asmera", "Africa/Asmara"),
    ("Africa/Timbuktu", "Africa/Bamako"),
    ("America/Coral_Harbour", "America/Atikokan"),
    ("America/Virgin", "America/St_Thomas"),
    ("Antarctica/South_Pole", "Antarctica/McMurdo"),
    ("Atlantic/Jan_Mayen", "Arctic/Longyearbyen"),
    ("Iceland", "Atlantic/Reykjavik"),
    ("Pacific/Ponape", "Pacific/Pohnpei"),
    ("Pacific/Truk", "Pacific/Chuuk"),
    ("Pacific/Yap", "Pacific/Chuuk"),
];

struct Directory {
    dir: PathBuf,
    names: Vec<TimeZoneName>,
    /// The files that were read. `None` is a file that is not correct.
    zones: Mutex<HashMap<String, Option<Arc<Tzif>>>>,
}

/// The time zones of one zoneinfo directory. A copy is cheap: all copies share the files that were read.
#[derive(Clone)]
pub struct ZoneInfo {
    shared: Arc<Directory>,
}

fn is_tzif(path: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 4];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && &magic == b"TZif"
}

/// Find the TZif files below a directory. The names are relative to `base` and use `/`.
fn collect(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(base) else { continue };
        let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        if NOT_ZONES.contains(&name.as_str()) {
            continue;
        }
        // `fs::metadata` follows a symbolic link. Some systems make each link a symbolic link.
        let Ok(meta) = fs::metadata(&path) else { continue };
        if meta.is_dir() {
            collect(base, &path, out);
        } else if is_tzif(&path) {
            out.push(name);
        }
    }
}

/// The links of `tzdata.zi`: a line `L target name` makes `name` a second name of `target`.
fn links(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some("L"), Some(target), Some(name)) = (parts.next(), parts.next(), parts.next()) {
            out.insert(name.to_string(), target.to_string());
        }
    }
    out
}

/// The time zone names of `zone.tab`: the third column.
fn country_zones(text: &str) -> HashSet<String> {
    text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').nth(2)).map(str::to_string).collect()
}

impl ZoneInfo {
    /// Read the names of the time zones in a zoneinfo directory. `None` if the directory has no time zone.
    /// The function reads the rules of a time zone at the first use of that time zone.
    pub fn open(dir: &Path) -> Option<ZoneInfo> {
        let mut found = Vec::new();
        collect(dir, dir, &mut found);
        if found.is_empty() {
            return None;
        }
        found.sort();
        let links = fs::read_to_string(dir.join("tzdata.zi")).map(|t| links(&t)).unwrap_or_default();
        // ECMA-402: a name in `zone.tab` is a primary identifier, also when the database makes it a link.
        // Thus the time zones of two countries stay different.
        let countries = fs::read_to_string(dir.join("zone.tab")).map(|t| country_zones(&t)).unwrap_or_default();
        let known: HashSet<&str> = found.iter().map(String::as_str).collect();
        let names = found
            .iter()
            .map(|name| {
                let legacy = LEGACY_PRIMARY.iter().find(|(old, new)| old == name && countries.contains(*new) && known.contains(new));
                let primary = match (legacy, links.get(name)) {
                    (Some((_, new)), _) => new.to_string(),
                    (None, Some(target)) if !countries.contains(name) && known.contains(target.as_str()) => target.clone(),
                    _ => name.clone(),
                };
                TimeZoneName { name: name.clone(), primary }
            })
            .collect();
        Some(ZoneInfo { shared: Arc::new(Directory { dir: dir.to_path_buf(), names, zones: Mutex::new(HashMap::new()) }) })
    }

    /// The time zones of the operating system. `None` if the system has no zoneinfo directory.
    /// The function reads the directory one time for each process.
    pub fn system() -> Option<ZoneInfo> {
        static SYSTEM: OnceLock<Option<ZoneInfo>> = OnceLock::new();
        SYSTEM.get_or_init(|| SYSTEM_DIRS.iter().find_map(|dir| ZoneInfo::open(Path::new(dir)))).clone()
    }

    fn zone(&self, id: &str) -> Option<Arc<Tzif>> {
        let mut zones = self.shared.zones.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(zone) = zones.get(id) {
            return zone.clone();
        }
        // Read only a name of the list. Thus a name cannot point outside of the directory.
        // A second name of a time zone uses the rules of the primary identifier.
        let listed = self.shared.names.iter().find(|n| n.name == id);
        let zone = listed.and_then(|n| fs::read(self.shared.dir.join(&n.primary)).ok()).and_then(|bytes| Tzif::parse(&bytes)).map(Arc::new);
        zones.insert(id.to_string(), zone.clone());
        zone
    }
}

impl TimeZoneData for ZoneInfo {
    fn identifiers(&self) -> Vec<TimeZoneName> {
        self.shared.names.clone()
    }
    fn offset(&self, id: &str, epoch_seconds: i64) -> Option<i32> {
        Some(self.zone(id)?.offset(epoch_seconds))
    }
    fn next_transition(&self, id: &str, epoch_seconds: i64) -> Option<i64> {
        self.zone(id)?.next_transition(epoch_seconds)
    }
    fn previous_transition(&self, id: &str, epoch_seconds: i64) -> Option<i64> {
        self.zone(id)?.previous_transition(epoch_seconds)
    }
}

/// The identifier of the time zone of the operating system: the `TZ` variable, or the target of `/etc/localtime`.
/// `None` if the system does not say.
pub fn system_time_zone() -> Option<String> {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':');
        if !tz.is_empty() && !tz.starts_with('/') {
            return Some(tz.to_string());
        }
    }
    let target = fs::read_link("/etc/localtime").ok()?;
    let text = target.to_string_lossy();
    let (_, name) = text.split_once("zoneinfo/")?;
    Some(name.to_string())
}

/// A clock for a program on a desktop system: the system clock and the time zone of the operating system.
/// The time zone is `UTC` when the system does not give a name that `zones` has.
pub struct LocalClock {
    time_zone: String,
}

impl LocalClock {
    pub fn new(zones: Option<&ZoneInfo>) -> LocalClock {
        let known = |name: &String| zones.is_some_and(|z| z.shared.names.iter().any(|n| n.name.eq_ignore_ascii_case(name)));
        LocalClock { time_zone: system_time_zone().filter(known).unwrap_or_else(|| "UTC".into()) }
    }
}

impl Clock for LocalClock {
    fn now(&self) -> i128 {
        gloria_js::clock::SystemClock.now()
    }
    fn time_zone(&self) -> String {
        self.time_zone.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_lines() {
        let l = links("# version 2026a\nZ Asia/Kolkata 5:53:28 - LMT 1854 Jun 28\nL Asia/Kolkata Asia/Calcutta\nL Etc/UTC UTC\n");
        assert_eq!(l.len(), 2);
        assert_eq!(l["Asia/Calcutta"], "Asia/Kolkata");
        let c = country_zones("# comment\nNO\t+5955+01045\tEurope/Oslo\nDE\t+5230+01322\tEurope/Berlin\tmost of Germany\n");
        assert!(c.contains("Europe/Oslo") && c.contains("Europe/Berlin") && c.len() == 2);
    }

    /// These checks need the time zone files of the operating system. They do nothing on a system without them.
    #[test]
    fn system_zones() {
        let Some(zones) = ZoneInfo::system() else { return };
        let names = zones.identifiers();
        assert!(names.iter().any(|n| n.name == "America/New_York"));
        assert!(!names.iter().any(|n| n.name == "posixrules" || n.name.starts_with("right/")));
        // 2019-11-03T06:00Z: the end of daylight saving time.
        assert_eq!(zones.offset("America/New_York", 1_572_760_799), Some(-4 * 3600));
        assert_eq!(zones.offset("America/New_York", 1_572_760_800), Some(-5 * 3600));
        assert_eq!(zones.next_transition("America/New_York", 1_555_448_460), Some(1_572_760_800));
        // A year after the table of the file: the footer gives the rule.
        assert_eq!(zones.offset("America/New_York", 4_102_444_800 + 180 * 86_400), Some(-4 * 3600));
        assert_eq!(zones.offset("Mars/Olympus_Mons", 0), None);
        assert_eq!(zones.offset("../../etc/passwd", 0), None);
    }
}
