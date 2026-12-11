//! Scripts and user interaction together: the DOM events fire before the default actions, a listener can cancel a
//! default action, and the functions of a script call the code of the page.

mod common;

use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::dom::DomTree;
use gloria::host::ScriptedResponse;
use gloria::page::LogLevel;

fn log(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().map(|e| format!("{}{}", if e.level == LogLevel::Error { "ERROR " } else { "" }, e.text)).collect()
}

/// A sign-in page with a script. The script shows an error while the access code is short. It asks the user to
/// accept the terms at the first submission: it cancels that `submit` event.
const SIGN_IN: &str = r#"<!doctype html><title>Sign in</title>
<style>html,body{margin:0;font-size:20px;line-height:20px} input,button{font:20px/20px monospace;border:0;padding:0;margin:0}</style>
<form id=f method=post action="/session">
  <input id=user name=user type=email required><input id=code name=code type=password required>
  <button id=go>Sign in</button>
</form>
<p id=note></p>
<script>
  const code = document.getElementById('code'), note = document.getElementById('note'), form = document.getElementById('f');
  let asked = false;
  window.marker = 'old document';
  setInterval(() => console.log('tick of the old document'), 50);
  code.addEventListener('input', (e) => {
    const short = code.value.length < 6;
    code.classList.toggle('bad', short);
    note.textContent = short ? 'The access code has 6 characters or more.' : '';
    console.log('input', e.type, code.value.length, short);
  });
  form.addEventListener('submit', (e) => {
    console.log('submit', e.submitter && e.submitter.id, e.cancelable);
    if (!asked) {
      asked = true;
      e.preventDefault();
      note.textContent = 'Press the button again to accept the terms.';
    }
  });
</script>"#;

#[test]
fn a_script_validates_and_cancels_the_first_submission() {
    let mut h = empty();
    let (login, session, welcome) = (format!("{ORIGIN}/login"), format!("{ORIGIN}/session"), format!("{ORIGIN}/welcome"));
    h.net.respond("GET", &login, ScriptedResponse::html(SIGN_IN));
    h.net.respond("POST", &session, ScriptedResponse::redirect(303, "/welcome"));
    h.net.respond(
        "GET",
        &welcome,
        ScriptedResponse::html("<title>Connected</title><p id=m></p><script>document.getElementById('m').textContent = 'marker: ' + typeof window.marker;</script>"),
    );
    h.page.navigate(&login);
    h.settle();
    h.net.take_requests();

    h.click_id("user");
    h.text("li@example.com");
    h.key("Tab");
    h.text("abc");
    // The timer of the document runs: the clock of the harness moves at each click.
    assert_eq!(log(&mut h), ["tick of the old document", "input input 3 true"]);
    h.settle();
    assert!((h.page.dom().attr(h.id("code"), "class") == Some("bad")));
    assert!(h.texts().iter().any(|t| t.contains("6 characters")));
    h.text("def");
    h.settle();
    assert!(!(h.page.dom().attr(h.id("code"), "class") == Some("bad")));
    log(&mut h);

    // The first submission: the listener cancels the event. The page sends no request.
    h.click_id("go");
    h.settle();
    assert_eq!(log(&mut h), ["tick of the old document", "submit go true"]);
    assert!(h.net.take_requests().is_empty());
    assert_eq!(h.page.url(), login);
    assert!(h.texts().iter().any(|t| t.contains("terms")));

    // The second submission goes to the POST and to the redirect.
    h.click_id("go");
    h.settle();
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!((requests[0].method.as_str(), requests[0].url.as_str()), ("POST", session.as_str()));
    assert_eq!(String::from_utf8_lossy(&requests[0].body), "user=li%40example.com&code=abcdef");
    assert_eq!((requests[1].method.as_str(), requests[1].url.as_str()), ("GET", welcome.as_str()));
    assert_eq!(h.page.url(), welcome);
    assert_eq!(h.page.title(), "Connected");
    // The new document has a new global object, and the timer of the old document does not run.
    assert!(h.texts().iter().any(|t| t == "marker: undefined"), "{:?}", h.texts());
    log(&mut h);
    h.clock.advance(500.0);
    h.settle();
    assert_eq!(log(&mut h), Vec::<String>::new());
}

#[test]
fn the_events_fire_before_the_default_actions() {
    let mut h = harness(&format!(
        r#"{PLAIN}<input id=t><input type=checkbox id=c><input type=checkbox id=no><a id=l href="/next">link</a>
        <script>
          const say = (e) => console.log(e.type, e.target.id, e.target.type === 'checkbox' ? e.target.checked : e.target.value ?? '');
          for (const kind of ['pointerdown', 'mousedown', 'focus', 'focusin', 'pointerup', 'mouseup', 'click', 'input', 'change', 'blur', 'focusout', 'keydown', 'keyup', 'beforeinput'])
            document.addEventListener(kind, say, true);
          document.getElementById('no').addEventListener('click', (e) => e.preventDefault());
          document.getElementById('l').addEventListener('click', (e) => e.preventDefault());
          document.getElementById('t').addEventListener('keydown', (e) => {{ if (e.key === 'Backspace') e.preventDefault(); }});
        </script>"#
    ));
    h.click_id("t");
    assert_eq!(log(&mut h), ["pointerdown t ", "mousedown t ", "focus t ", "focusin t ", "pointerup t ", "mouseup t ", "click t "]);
    h.text("ab");
    // Text without a key has the key events of an on-screen keyboard.
    assert_eq!(log(&mut h), ["keydown t ", "beforeinput t ", "input t ab", "keyup t ab"]);
    // A canceled `keydown` stops the default action of the key.
    h.key("Backspace");
    assert_eq!(h.value("t"), "ab");
    assert_eq!(log(&mut h), ["keydown t ab", "keyup t ab"]);
    // The `change` event of the text control fires before the `blur` event. The check box changes before `click`.
    h.click_id("c");
    assert_eq!(
        log(&mut h),
        ["pointerdown c false", "mousedown c false", "change t ab", "blur t ab", "focusout t ab", "focus c false", "focusin c false", "pointerup c false", "mouseup c false", "click c true", "input c true", "change c true"]
    );
    // A canceled `click` puts the check box back, and it does not follow the link.
    h.click_id("no");
    assert!(!h.checked("no"));
    assert!(!log(&mut h).iter().any(|l| l.starts_with("input") || l.starts_with("change")));
    h.click_id("l");
    h.settle();
    assert!(h.net.take_requests().is_empty());
    h.key("Space");
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

/// Text from an on-screen keyboard has `keydown` and `keyup` with the key `Unidentified`. Text between the
/// `KeyDown` and the `KeyUp` of a hardware key does not get these events again.
#[test]
fn text_without_a_key_has_key_events() {
    use gloria::page::{InputEvent, Key, Modifiers};
    let mut h = harness(&format!(
        r#"{PLAIN}<input id=t>
        <script>
          const t = document.getElementById('t');
          for (const kind of ['keydown', 'keyup']) t.addEventListener(kind, (e) => {{ console.log(e.type, e.key, e.keyCode); e.preventDefault(); }});
        </script>"#
    ));
    h.click_id("t");
    h.text("a");
    assert_eq!(log(&mut h), ["keydown Unidentified 229", "keyup Unidentified 229"]);
    // The listener canceled `keydown`, and the text is in the field.
    assert_eq!(h.value("t"), "a");
    let key = Key::Character('b');
    h.page.handle_event(InputEvent::KeyDown { key: key.clone(), modifiers: Modifiers::default() });
    h.page.handle_event(InputEvent::Text("b".to_string()));
    h.page.handle_event(InputEvent::KeyUp { key, modifiers: Modifiers::default() });
    assert_eq!(log(&mut h), ["keydown b 66", "keyup b 66"]);
    assert_eq!(h.value("t"), "ab");
}

#[test]
fn the_functions_of_a_script_call_the_page() {
    let mut h = harness(&format!(
        r#"{PLAIN}<form id=f action="/go"><input id=a name=a required value=x><input id=b name=b type=checkbox><button id=s>go</button></form>
        <a id=j href="javascript:document.title = 'from a link'">run</a>
        <script>
          const f = document.getElementById('f'), a = document.getElementById('a'), b = document.getElementById('b');
          f.addEventListener('submit', (e) => console.log('submit event'));
          f.addEventListener('reset', (e) => console.log('reset event'));
          a.addEventListener('invalid', (e) => console.log('invalid event'));
          a.addEventListener('focus', () => console.log('focus event'));
          b.addEventListener('click', () => console.log('click event', b.checked));
        </script>"#
    ));
    let run = |h: &mut Harness, code: &str| {
        let r = h.page.eval(code);
        h.settle();
        r.unwrap_or_else(|e| panic!("{code}: {e}"))
    };
    // `focus()`, `select()`, and the selection.
    assert_eq!(run(&mut h, "a.focus(); a.value = 'h\u{e9}llo'; a.select(); [document.activeElement.id, a.selectionStart, a.selectionEnd].join()"), "a,0,5");
    assert_eq!(h.page.focused(), Some(h.id("a")));
    assert_eq!(h.page.dom().selection(h.id("a")), (0, 6));
    assert_eq!(run(&mut h, "a.setSelectionRange(1, 2); a.selectionStart + ',' + a.selectionEnd"), "1,2");
    assert_eq!(run(&mut h, "a.blur(); String(document.activeElement && document.activeElement.localName)"), "body");
    assert_eq!(h.page.focused(), None);
    // `click()` does the activation behavior. `reset()` uses the reset of the page.
    assert_eq!(run(&mut h, "b.click(); b.checked"), "true");
    assert!(h.checked("b"));
    assert_eq!(run(&mut h, "f.reset(); a.value + ',' + b.checked"), "x,false");
    assert_eq!(log(&mut h), ["focus event", "click event true", "reset event"]);
    // The validation is the validation of the page.
    assert_eq!(run(&mut h, "a.value = ''; [a.checkValidity(), a.validity.valueMissing, a.validationMessage, f.checkValidity()].join()"), "false,true,Fill in this field.,false");
    assert_eq!(run(&mut h, "a.value = 'x'; a.setCustomValidity('Not this name.'); [a.checkValidity(), a.validity.customError, a.validationMessage].join()"), "false,true,Not this name.");
    assert_eq!(run(&mut h, "a.reportValidity()"), "false");
    assert_eq!(h.page.validation_message().map(|(_, m)| m.to_string()), Some("Not this name.".to_string()));
    // `requestSubmit()` validates: the form does not submit.
    run(&mut h, "f.requestSubmit()");
    assert!(h.net.take_requests().is_empty());
    log(&mut h);
    // A `javascript:` URL runs in the document. The page does not navigate.
    h.click_id("j");
    h.settle();
    assert_eq!(h.page.title(), "from a link");
    assert_eq!(h.page.url(), format!("{ORIGIN}/"));
    // `requestSubmit()` of a valid form fires `submit`. `submit()` does not, and it does not validate.
    h.net.respond("GET", &format!("{ORIGIN}/go?a=x"), ScriptedResponse::html("<title>one</title>"));
    run(&mut h, "a.setCustomValidity(''); f.requestSubmit()");
    assert_eq!(log(&mut h), ["submit event"]);
    assert_eq!(h.page.title(), "one");

    let mut h = harness(&format!("{PLAIN}<form id=f action='/go'><input name=a required></form>"));
    h.net.respond("GET", &format!("{ORIGIN}/go?a="), ScriptedResponse::html("<title>two</title><script>setTimeout(() => {{ location.href = '/three'; }}, 10);</script>"));
    h.net.respond("GET", &format!("{ORIGIN}/three"), ScriptedResponse::html("<title>three</title><script>console.log(location.pathname)</script>"));
    h.page.eval("document.getElementById('f').submit()").unwrap();
    h.settle();
    assert_eq!(h.page.title(), "two");
    // A script navigates with `location`.
    h.clock.advance(20.0);
    h.settle();
    assert_eq!(h.page.title(), "three");
    assert_eq!(log(&mut h), ["/three"]);
    assert_eq!(h.page.eval("history.length").as_deref(), Ok("3"));
    h.page.eval("history.back()").unwrap();
    h.settle();
    assert_eq!(h.page.title(), "two");
}

/// A touch that becomes a scroll gesture: the host cancels the pointer, and the button gets no `click`.
#[test]
fn a_canceled_pointer_does_not_click() {
    let mut h = harness(&format!(
        "{PLAIN}<button id=b>Go</button><script>
        const b = document.getElementById('b');
        for (const t of ['pointerdown', 'pointercancel', 'pointerup', 'click']) b.addEventListener(t, (e) => console.log(e.type));
        </script>"
    ));
    let r = h.rect("b");
    let (x, y) = (r.x + 5.0, r.y + 5.0);
    h.down(x, y);
    assert!(h.page.dom().state(h.id("b")).contains(gloria::dom::ElementState::ACTIVE));
    h.page.handle_event(gloria::page::InputEvent::PointerCancel);
    h.settle();
    assert!(!h.page.dom().state(h.id("b")).contains(gloria::dom::ElementState::ACTIVE));
    assert_eq!(log(&mut h), ["pointerdown", "pointercancel"]);
    // A cancel without a press does nothing.
    h.page.handle_event(gloria::page::InputEvent::PointerCancel);
    assert_eq!(log(&mut h), Vec::<String>::new());
}
