//! The Gloria browser. Today it is an empty shell: it reads one JS file and gives it to the engine.
//! Layout and the DOM tree come later.

use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: gloria <file.js>");
        return ExitCode::from(2);
    };
    let src = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let mut engine = gloria_js::Engine::new();
    // The time zone rules and the system time zone come from the operating system.
    let zones = gloria_tzif::ZoneInfo::system();
    engine.set_clock(Box::new(gloria_tzif::LocalClock::new(zones.as_ref())));
    if let Some(zones) = zones {
        engine.set_time_zone_data(Box::new(zones));
    }
    engine.install_test_host();
    engine.set_locale_data(Box::new(gloria_locale_data::Cldr));
    let result = engine.eval_script(&src).and_then(|text| engine.run_jobs().map(|()| text));
    for line in engine.take_output() {
        println!("{line}");
    }
    match result {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
