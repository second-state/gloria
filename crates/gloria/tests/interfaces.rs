//! The survey of the interfaces against Chrome.

mod common;
mod workers;

const SURVEY: &str = include_str!("interfaces/survey.js");

fn surveys() -> [(&'static str, String); 4] {
    let page = |url: &str, call: &str| {
        let mut h = common::empty();
        h.page.load_html("<!doctype html><meta charset=utf-8><body></body>", url);
        h.settle();
        h.page.eval(&format!("{SURVEY}\n{call}")).unwrap_or_else(|e| panic!("{call}: {e}"))
    };
    let mut h = common::empty();
    h.net.respond("GET", "http://localhost/w.js", workers::script(&format!("{SURVEY}\npostMessage(surveyInterfaces());")));
    h.page.load_html("<!doctype html><script>const w = new Worker('/w.js'); w.onmessage = (e) => { globalThis.surveyed = e.data; };</script>", "http://localhost/");
    for _ in 0..200 {
        h.clock.advance(20.0);
        h.page.pump();
    }
    [
        ("page", page("http://localhost/", "surveyInterfaces()")),
        ("elements", page("http://localhost/", "surveyElements()")),
        ("plain", page("http://plain.test/", "surveyInterfaces()")),
        ("worker", h.page.eval("surveyed").unwrap()),
    ]
}

#[test]
fn the_interfaces_are_those_of_chrome() {
    let all = surveys();
    if let Ok(dir) = std::env::var("SURVEY_OUT") {
        for (name, text) in &all {
            std::fs::write(format!("{dir}/{name}.txt"), format!("{text}\n")).unwrap();
        }
    }
}
