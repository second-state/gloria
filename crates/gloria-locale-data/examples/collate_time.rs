//! The time of `localeCompare` and of `Intl.Collator` in a sort of 10000 strings.
//!
//! Usage: cargo run --release -p gloria-locale-data --example collate_time
//!
//! The times of one machine are in `docs/performance.md`. The size of this program is the measure for the
//! bytes of the tables: build it with and without `--no-default-features`.

use std::time::Instant;

const SETUP: &str = r#"
let seed = 1;
const next = n => (seed = (seed * 1103515245 + 12345) % 2147483648) % n;
const word = (from, count, length) => { let s = ''; for (let i = 0; i < length; i++) s += String.fromCharCode(from + next(count)); return s; };
const lists = {
    ascii: Array.from({ length: 10000 }, () => word(97, 26, 8)),
    'same prefix': Array.from({ length: 10000 }, () => 'a long common prefix of a title, number ' + word(97, 26, 6)),
    latin: Array.from({ length: 10000 }, () => word(0xE0, 23, 2) + word(97, 26, 6)),
    han: Array.from({ length: 10000 }, () => word(0x4E00, 5000, 3)),
    kana: Array.from({ length: 10000 }, () => word(0x3042, 80, 6)),
    thai: Array.from({ length: 10000 }, () => word(0xE40, 5, 1) + word(0xE01, 40, 5)),
};
"#;

fn main() {
    let mut engine = gloria_js::Engine::new();
    engine.set_locale_data(Box::new(gloria_locale_data::Cldr));
    engine.eval_script(SETUP).expect("the setup runs");
    for (name, locale) in [("ascii", "en"), ("same prefix", "en"), ("latin", "en"), ("latin", "de"), ("han", "zh"), ("kana", "ja"), ("thai", "th")] {
        for (kind, source) in [
            ("compare", format!("{{ const c = new Intl.Collator('{locale}'); lists['{name}'].slice().sort(c.compare).length }}")),
            ("localeCompare", format!("lists['{name}'].slice().sort((a, b) => a.localeCompare(b, '{locale}')).length")),
        ] {
            let mut best = f64::INFINITY;
            for _ in 0..3 {
                let start = Instant::now();
                engine.eval_script(&source).expect("the sort runs");
                best = best.min(start.elapsed().as_secs_f64() * 1000.0);
            }
            println!("{name:12} {locale} {kind:14} {best:8.1} ms");
        }
    }
}
