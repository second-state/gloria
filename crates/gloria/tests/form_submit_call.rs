//! A script submits a form: the request has the form as it is at the call (HTML Standard, "submit"). The expected values are
//! the values of Chrome 159 with a server.

mod common;

use common::{harness, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;

/// The requests of a page that makes the form `m` and runs a script.
fn sent(script: &str) -> Vec<String> {
    let mut h = run(script);
    h.settle();
    h.net.requests().iter().map(|r| format!("{} {} {}", r.method, r.url.trim_start_matches(ORIGIN), String::from_utf8_lossy(&r.body))).collect()
}

fn run(script: &str) -> Harness {
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<body><script>const o = []; const m = document.createElement('form'); m.method = 'post'; m.action = '/r';
        m.innerHTML = '<input name=a value=1><input type=password name=p value=secret><button name=b value=2>x</button>'; document.body.append(m);</script>"
    ));
    for url in ["/r", "/x", "/other"] {
        h.net.respond("POST", &format!("{ORIGIN}{url}"), ScriptedResponse { status: 204, ..ScriptedResponse::html("") });
    }
    h.page.eval(script).unwrap_or_else(|e| panic!("{script}: {e}"));
    h
}

#[test]
fn a_change_after_the_call_does_not_change_the_request() {
    let all = "POST /r a=1&p=secret";
    let with_button = "POST /r a=1&p=secret&b=2";
    assert_eq!(sent("m.submit(); m.remove()"), [all]);
    assert_eq!(sent("m.submit(); m.p.value = ''"), [all]);
    assert_eq!(sent("m.querySelector('button').click(); m.p.value = ''"), [with_button]);
    assert_eq!(sent("m.querySelector('button').click(); m.remove()"), [with_button]);
    assert_eq!(sent("m.requestSubmit(); m.remove()"), [all]);
    assert_eq!(sent("m.requestSubmit(); m.action = '/other'"), [all]);
    assert_eq!(sent("m.onsubmit = () => { m.p.value = 'hashed'; setTimeout(() => m.p.value = '', 0); }; m.requestSubmit()"), ["POST /r a=1&p=hashed"]);
}

#[test]
fn the_last_submission_of_a_form_is_the_one() {
    assert_eq!(sent("m.submit(); m.action = '/x'; m.submit()"), ["POST /x a=1&p=secret"]);
}

#[test]
fn a_form_that_is_not_in_the_document_sends_nothing() {
    assert_eq!(sent("m.remove(); m.submit(); m.requestSubmit()"), [""; 0]);
}

/// The form submits nothing while its own event runs. A listener that the page stopped does not lock the form.
#[test]
fn a_submission_in_the_event_of_a_submission_does_nothing() {
    assert_eq!(sent("m.onsubmit = (e) => { m.requestSubmit(); m.querySelector('button').click(); e.preventDefault(); }; m.requestSubmit()"), [""; 0]);
    let mut h = run("m.onsubmit = () => { throw new Error('x'); }; m.requestSubmit(); m.onsubmit = null; 0");
    h.settle();
    h.page.eval("m.requestSubmit(); 0").unwrap();
    h.settle();
    assert_eq!(h.net.requests().len(), 2);
}

/// The requests that wait are in the budget of the messages.
#[test]
fn the_submissions_of_many_forms_have_a_limit() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<iframe name=f></iframe>"));
    h.page.set_message_limit(8 << 20);
    h.page.eval("const big = 'x'.repeat(1 << 20); for (let i = 0; i < 100; i++) { const m = document.createElement('form'); m.target = 'f'; m.innerHTML = '<input name=a>'; m.elements.a.value = big; document.body.append(m); m.submit(); m.remove(); } 0").unwrap();
    let log = h.page.take_log().iter().filter(|m| m.text.contains("no memory for the body of the form")).count();
    assert_eq!(log, 92 + 1);
}

/// A script makes an `iframe` and submits a form to it in the same task. The page stays.
#[test]
fn a_form_goes_to_a_frame_of_the_same_task() {
    let frame = "const i = document.createElement('iframe'); i.name = 'f'; document.body.append(i); m.target = 'f';";
    for script in [
        format!("{frame} m.submit()"),
        format!("{frame} m.querySelector('button').click()"),
        // The old frame with the name is not in the document.
        format!("document.body.insertAdjacentHTML('beforeend', '<iframe name=f></iframe>'); frames.f; document.querySelector('iframe').remove(); {frame} m.submit()"),
        format!("{frame} frames.f; i.name = 'g'; m.target = 'g'; m.submit()"),
        format!("{frame} open('/r', 'f')"),
    ] {
        let mut h = run("0");
        h.net.respond("POST", &format!("{ORIGIN}/r"), ScriptedResponse::html("<title>answer</title>"));
        h.net.respond("GET", &format!("{ORIGIN}/r"), ScriptedResponse::html("<title>answer</title>"));
        h.page.eval(&format!("{script}; 0")).unwrap();
        h.settle();
        let state = h.page.eval("[location.pathname, document.querySelector('iframe').contentDocument.title].join()").unwrap();
        assert_eq!(state, "/,answer", "{script}");
    }
    // The frame goes away before the navigation: the page stays.
    let mut h = run("0");
    h.net.respond("POST", &format!("{ORIGIN}/r"), ScriptedResponse::html("<title>answer</title>"));
    h.page.eval(&format!("{frame} m.submit(); i.remove(); 0")).unwrap();
    h.settle();
    assert_eq!(h.page.eval("location.pathname + document.title").unwrap(), "/");
}
