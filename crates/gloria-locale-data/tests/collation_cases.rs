//! The order of `Intl.Collator` for lists of many languages is the order of Chrome. `collation/cases.js` has the lists, and
//! `collation/cases.txt` has the result of Chrome. After a change of a case, write the text again with `collation/chrome.py`.
#![cfg(feature = "all-locales")]

use gloria_js::Engine;

fn engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_locale_data(Box::new(gloria_locale_data::Cldr));
    engine
}

#[test]
fn the_order_is_the_order_of_chrome() {
    let mut engine = engine();
    engine.eval_script(include_str!("collation/cases.js")).expect("the cases compile");
    let ours = engine.eval_script("run()").expect("the cases run");
    let chrome = include_str!("collation/cases.txt");
    assert_eq!(ours.lines().count(), chrome.lines().count());
    let mut case = "";
    let mut wrong = Vec::new();
    for (a, b) in ours.lines().zip(chrome.lines()) {
        if b.starts_with("## ") {
            case = b;
        }
        if a != b {
            let at = a.split(" | ").zip(b.split(" | ")).position(|(x, y)| x != y).unwrap_or(0);
            let part = |s: &str| s.split(" | ").skip(at.saturating_sub(1)).take(6).collect::<Vec<_>>().join(" | ");
            wrong.push(format!("{case}\n  ours   {}\n  chrome {}", part(a), part(b)));
        }
    }
    assert!(wrong.is_empty(), "{} cases are different:\n{}", wrong.len(), wrong.join("\n"));
}
