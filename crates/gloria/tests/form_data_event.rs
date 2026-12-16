//! The event `formdata` and `FormDataEvent` (HTML Standard, "constructing the entry list"). The expected values are the values of
//! Chrome 159; each difference has a note.

mod common;

use common::{harness, Harness, ORIGIN, PLAIN};
use gloria::input::PickedFile;

const FORM: &str = "<form id=f action=/n><input name=a value=1><button id=b name=go value=x>go</button><button id=plain type=button>p</button></form>
    <form id=other><button id=ob>o</button></form>";
const START: &str = "<script>const $ = (s) => document.getElementById(s); const f = $('f'), o = [];
    const t = (f) => { try { const v = f(); return v === undefined ? 'ok' : String(v); } catch (e) { return e.name; } };</script>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{body}{START}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn the_constructor_of_form_data_gives_the_event() {
    let mut h = page(FORM);
    let code = "let keep; f.onformdata = (e) => {
            o.push(e.constructor.name, e.type, e.bubbles, e.cancelable, e.composed, e.isTrusted, e.target === f, e.formData instanceof FormData, e.formData === e.formData, [...e.formData.keys()]);
            e.formData.append('extra', '2'); o.push(t(() => new FormData(f)), t(() => f.submit()), t(() => f.requestSubmit())); keep = e.formData; };
        const d = new FormData(f, $('b')); keep.append('late', '1'); o.push(d === keep, [...d.keys()]); f.onformdata = null; o.push([...new FormData(f).keys()]); o.join()";
    assert_eq!(eval(&mut h, code), "FormDataEvent,formdata,true,false,false,true,true,true,true,a,go,InvalidStateError,ok,ok,false,a,go,extra,a");
    h.settle();
    // `submit()` in the event does nothing.
    assert_eq!(h.net.requests().len(), 0);
    let code = "[t(() => [...new FormData(f, $('plain')).keys()]), t(() => [...new FormData(f, f).keys()]), t(() => [...new FormData(f, $('ob')).keys()]), t(() => [...new FormData(f, null).keys()]), t(() => new FormData(null)), t(() => new FormData($('b')))].join()";
    assert_eq!(eval(&mut h, code), "TypeError,TypeError,NotFoundError,a,TypeError,TypeError");
}

#[test]
fn the_interface() {
    let mut h = page(FORM);
    let code = "const d = new FormData(), e = new FormDataEvent('x', { formData: d, bubbles: true }); let seen = 0; document.addEventListener('formdata', () => seen++); new FormData(f);
        [t(() => new FormDataEvent('x')), t(() => new FormDataEvent('x', {})), t(() => new FormDataEvent('x', { formData: {} })), t(() => new FormDataEvent('x', { formData: null })),
         e.formData === d, e.bubbles, e.isTrusted, FormDataEvent.length, e, 'onformdata' in HTMLElement.prototype, 'onformdata' in window, 'onformdata' in document, seen].join()";
    assert_eq!(eval(&mut h, code), "TypeError,TypeError,TypeError,TypeError,true,true,false,2,[object FormDataEvent],true,true,true,1");
}

/// The list is complete before the event.
#[test]
fn the_submission_sends_the_list_of_the_event() {
    let mut h = page(FORM);
    eval(&mut h, "f.onsubmit = () => o.push('submit'); f.onformdata = (e) => { o.push('formdata'); e.formData.set('a', 'changed'); e.formData.append('new', 'é'); f.elements.a.value = 'other'; $('b').click(); f.submit(); f.requestSubmit(); }; 0");
    // A response without a content: the document stays.
    for query in ["a=changed&go=x&new=%C3%A9", "a=changed&new=%C3%A9"] {
        h.net.respond("GET", &format!("{ORIGIN}/n?{query}"), gloria::host::ScriptedResponse { status: 204, ..gloria::host::ScriptedResponse::html("") });
    }
    h.click_id("b");
    assert_eq!(h.net.requests().iter().map(|r| r.url.clone()).collect::<Vec<_>>(), vec![format!("{ORIGIN}/n?a=changed&go=x&new=%C3%A9")]);
    assert_eq!(eval(&mut h, "o.splice(0).join()"), "submit,formdata");
    eval(&mut h, "f.submit(); 0");
    h.settle();
    assert_eq!(h.net.requests().last().unwrap().url, format!("{ORIGIN}/n?a=changed&new=%C3%A9"));
    assert_eq!(h.net.requests().len(), 2);
    // A listener that does nothing: the value of the control at the start of the event.
    eval(&mut h, "o.length = 0; f.onformdata = () => { f.elements.a.value = 'late'; }; f.submit(); 0");
    h.settle();
    assert_eq!(h.net.requests().last().unwrap().url, format!("{ORIGIN}/n?a=other"));
}

#[test]
fn a_form_that_goes_away_in_the_event_sends_nothing() {
    let mut h = page(FORM);
    eval(&mut h, "f.onformdata = () => { o.push('formdata'); f.remove(); }; f.submit(); 0");
    h.settle();
    assert_eq!(eval(&mut h, "o.join()"), "formdata");
    assert_eq!(h.net.requests().len(), 0);
}

/// The standard constructs the list before it looks at the method. Chrome gives no event for the method `dialog`.
#[test]
fn the_method_dialog() {
    let mut h = page("<form id=f></form><dialog id=dlg open><form id=df method=dialog><input name=z value=1><button id=db value=r>x</button></form></dialog>");
    eval(&mut h, "$('df').onformdata = (e) => o.push([...e.formData.keys()]); $('db').click(); 0");
    h.settle();
    assert_eq!(eval(&mut h, "[o, $('dlg').open, $('dlg').returnValue].join()"), "z,false,r");
}

/// A task that the page stops in the event must not leave the form in the state "constructing entry list".
#[test]
fn a_stopped_listener_does_not_lock_the_form() {
    let mut h = page(FORM);
    h.page.set_step_budget(2_000_000);
    eval(&mut h, "f.onformdata = () => { for (;;); }; 0");
    assert!(h.page.eval("new FormData(f)").is_err());
    assert_eq!(eval(&mut h, "f.onformdata = null; [...new FormData(f).keys()].join()"), "a");
    eval(&mut h, "f.onformdata = () => { for (;;); }; 0");
    // The event runs in the call, so the page stops the script that submits.
    assert!(h.page.eval("f.submit()").is_err());
    h.settle();
    assert_eq!(h.net.requests().len(), 0);
    eval(&mut h, "f.onformdata = null; f.submit(); 0");
    h.settle();
    assert_eq!(h.net.requests().len(), 1);
}

/// The bytes of a file of the user go from the heap into the body, also if the listener clears the control or adds the file again.
#[test]
fn the_files_of_the_list() {
    let mut h = page("<form id=f method=post enctype=multipart/form-data action=/up><input type=file id=i name=n><button id=b>s</button></form>");
    let i = h.id("i");
    h.page.set_picked_files(i, vec![PickedFile { name: "a.txt".into(), mime_type: "text/plain".into(), last_modified: 1.0, bytes: b"hello".to_vec() }]);
    eval(&mut h, "f.onformdata = (e) => { const file = e.formData.get('n'); o.push(file === $('i').files[0], file.size); e.formData.append('m', file.slice(1, 3), 'part'); e.formData.append('k', file); $('i').value = ''; }; 0");
    h.click_id("b");
    let requests = h.net.requests();
    assert_eq!(requests.len(), 1);
    let body = String::from_utf8_lossy(&requests[0].body).to_string();
    let parts: Vec<&str> = body.split("\r\n").filter(|l| l.starts_with("Content-D") || (!l.starts_with("--") && !l.starts_with("Content-") && !l.is_empty())).collect();
    assert_eq!(
        parts,
        vec![
            "Content-Disposition: form-data; name=\"n\"; filename=\"a.txt\"", "hello",
            "Content-Disposition: form-data; name=\"m\"; filename=\"part\"", "el",
            "Content-Disposition: form-data; name=\"k\"; filename=\"a.txt\"", "hello",
        ]
    );
}
