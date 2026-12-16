//! `showPicker()` of `input` and `select` (HTML Standard, section 4.10.5.4), `HTMLScriptElement.supports`, and the
//! attributes `capture` and `webkitdirectory`. The expected values are the values of Chrome 159; each difference has a note.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::input::PickerKind;
use gloria::navigate::PageEvent;

const CONTROLS: &str = "<button id=b>b</button><input id=t><input id=d type=date value=2024-02-29><input id=dr type=date readonly><input id=dd type=date disabled>
    <input id=c type=color readonly><input id=fi type=file multiple accept='.txt' hidden><select id=s><option>1<option>2</select><select id=sd disabled><option>1</select>
    <select id=sh style='display:none'><option>1</select><select id=sl size=3><option>1</select><select id=se></select>
    <fieldset disabled><input id=fd type=date></fieldset>";

const START: &str = "<script>const $ = (s) => document.getElementById(s); let act = () => {}; const out = [];
    const show = (e) => { try { const v = e.showPicker(); return v === undefined ? 'ok' : String(v); } catch (e) { return e.name; } };
    const take = () => out.splice(0).join(' ');
    const det = (k, ty) => { const e = document.createElement(k); if (ty) e.type = ty; if (k === 'select') e.append(document.createElement('option')); return e; };
    onclick = (e) => { if (e.target.id === 'b') out.push(act()); }; onmessage = (e) => out.push(e.data);</script>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{body}{START}"))
}

/// The requests for a picker: the id of the control and the type of the picker.
fn requests(h: &mut Harness) -> Vec<(gloria::dom::NodeId, PickerKind)> {
    let asked = |e| match e {
        PageEvent::PickerRequested { node, kind, .. } => Some((node, kind)),
        _ => None,
    };
    h.page.take_events().into_iter().filter_map(asked).collect()
}

/// Clicks the button: its listener runs `code` with an activation of the user.
fn with_user(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("act = () => {code}; 0")).unwrap();
    h.click_id("b");
    h.page.eval("take()").unwrap()
}

#[test]
fn a_script_alone_opens_no_picker() {
    let mut h = page(CONTROLS);
    let all = "['t', 'd', 'dr', 'dd', 'fd', 'c', 'fi', 's', 'sd', 'sh', 'sl', 'se'].map((i) => i + ':' + show($(i))).join(' ')";
    assert_eq!(
        h.page.eval(all).unwrap(),
        "t:NotAllowedError d:NotAllowedError dr:InvalidStateError dd:InvalidStateError fd:InvalidStateError c:NotAllowedError fi:NotAllowedError s:NotAllowedError sd:InvalidStateError sh:NotAllowedError sl:NotAllowedError se:NotAllowedError"
    );
    h.settle();
    assert_eq!(requests(&mut h), vec![]);
    assert_eq!(h.page.eval("try { HTMLInputElement.prototype.showPicker.call($('s')) } catch (e) { e.name }").unwrap(), "TypeError");
    assert_eq!(h.page.eval("try { HTMLSelectElement.prototype.showPicker.call($('d')) } catch (e) { e.name }").unwrap(), "TypeError");
}

#[test]
fn one_action_of_the_user_opens_one_picker() {
    let mut h = page(CONTROLS);
    let (d, c, fi) = (h.id("d"), h.id("c"), h.id("fi"));
    assert_eq!(with_user(&mut h, "show($('d')) + show($('d')) + show($('c'))"), "okNotAllowedErrorNotAllowedError");
    assert_eq!(requests(&mut h), vec![(d, PickerKind::Date)]);
    // The color type has no `readonly`.
    assert_eq!(with_user(&mut h, "show($('c'))"), "ok");
    assert_eq!(requests(&mut h), vec![(c, PickerKind::Color)]);
    assert_eq!(with_user(&mut h, "show($('fi'))"), "ok");
    assert_eq!(requests(&mut h), vec![(fi, PickerKind::Files { multiple: true, accept: ".txt".into() })]);
    // `click()` and `showPicker()` share the action of the user. The click comes after the listener.
    assert_eq!(with_user(&mut h, "{ $('fi').click(); return show($('d')); }"), "ok");
    assert_eq!(requests(&mut h), vec![(d, PickerKind::Date)]);
    // A control without a picker uses the action too.
    assert_eq!(with_user(&mut h, "show($('t')) + show($('d'))"), "okNotAllowedError");
    // A control that is not in the document: a date control has no place for its picker, and a file control needs none.
    assert_eq!(with_user(&mut h, "show(det('input', 'date'))"), "ok");
    assert_eq!(requests(&mut h), vec![]);
    assert_eq!(with_user(&mut h, "show(det('input', 'file'))"), "ok");
    assert_eq!(requests(&mut h).len(), 1);
    // The action of the user is old.
    h.page.eval("act = () => {}; 0").unwrap();
    h.click_id("b");
    h.clock.advance(5001.0);
    assert_eq!(h.page.eval("show($('d'))").unwrap(), "NotAllowedError");
}

/// A control can change between the call and the end of the task.
#[test]
fn a_control_that_changes_after_the_call() {
    let mut h = page(CONTROLS);
    for change in ["$('d').disabled = true", "$('d').type = 'text'", "$('d').remove()"] {
        assert_eq!(with_user(&mut h, &format!("{{ const r = show($('d')); {change}; return r; }}")), "ok");
        assert_eq!(requests(&mut h), vec![], "{change}");
        h.page.eval("$('d')?.remove(); const n = det('input', 'date'); n.id = 'd'; document.body.append(n); 0").ok();
    }
}

#[test]
fn a_select_opens_its_list() {
    let mut h = page(CONTROLS);
    assert_eq!(with_user(&mut h, "show($('s'))"), "ok");
    assert_eq!(h.page.eval("$('s').matches(':open') + ' ' + (document.activeElement === $('s'))").unwrap(), "true false");
    h.key("Down");
    h.key("Enter");
    assert_eq!(h.page.eval("$('s').value + $('s').matches(':open')").unwrap(), "2false");
    // An element without a box uses no action of the user.
    assert_eq!(with_user(&mut h, "show($('sh')) + show(det('select')) + show($('sl')) + show($('s'))"), "NotSupportedErrorNotSupportedErrorokNotAllowedError");
    assert_eq!(h.page.eval("$('s').matches(':open') + '' + $('sl').matches(':open')").unwrap(), "falsefalse");
    assert_eq!(with_user(&mut h, "show($('se'))"), "ok");
    assert_eq!(requests(&mut h), vec![]);
}

/// A frame of another origin: only the file type and the color type open a picker. The standard examines first if the control
/// is mutable; Chrome gives `SecurityError` for the two disabled controls.
#[test]
fn a_frame_of_another_origin() {
    let inner = format!("<!doctype html>{PLAIN}{CONTROLS}{START}<script>act = () => parent.postMessage(['d', 's', 't', 'dd', 'sd', 'c', 'fi'].map((i) => i + ':' + show($(i))).join(' '), '*')</script>");
    let mut h = common::empty();
    for (page, frame, expected, count) in [
        ("http://a.test/", "http://b.test/f", "d:SecurityError s:SecurityError t:SecurityError dd:InvalidStateError sd:InvalidStateError c:ok fi:NotAllowedError", 1),
        ("http://a.test/same", "http://a.test/f", "d:ok s:NotAllowedError t:NotAllowedError dd:InvalidStateError sd:InvalidStateError c:NotAllowedError fi:NotAllowedError", 1),
    ] {
        h.net.respond("GET", page, ScriptedResponse::html(&format!("<!doctype html><body style='margin:0'><iframe src='{frame}' style='border:0;display:block'></iframe>{START}<script>onclick = null</script>")));
        h.net.respond("GET", frame, ScriptedResponse::html(&inner));
        h.page.navigate(page);
        h.settle();
        requests(&mut h);
        h.click(5.0, 5.0);
        h.clock.advance(1.0);
        h.settle();
        assert_eq!(h.page.eval("take()").unwrap(), expected, "{frame}");
        assert_eq!(requests(&mut h).len(), count, "{frame}");
    }
    // An action of the user in the page is no action in the frame.
    h.page.eval("onclick = () => { try { frames[0].document.getElementById('d').showPicker(); out.push('ok'); } catch (e) { out.push(e.name); } }; const p = document.createElement('button'); p.id = 'b'; p.textContent = 'b'; document.body.append(p); 0").unwrap();
    h.clock.advance(6000.0);
    h.settle();
    h.click_id("b");
    assert_eq!(h.page.eval("take()").unwrap(), "NotAllowedError");
}

#[test]
fn the_static_function_supports_and_the_attributes() {
    let mut h = page("");
    // Gloria has no speculation rules. Chrome gives `true` for them.
    assert_eq!(
        h.page.eval("['classic', 'module', 'importmap', 'speculationrules', 'MODULE', '', 'text/javascript', undefined].map((x) => HTMLScriptElement.supports(x)) + ' ' + HTMLScriptElement.supports.length").unwrap(),
        "true,true,true,false,false,false,false,false 1"
    );
    assert_eq!(h.page.eval("try { HTMLScriptElement.supports() } catch (e) { e.name }").unwrap(), "TypeError");
    assert_eq!(h.page.eval("const i = det('input'); const r = [i.webkitdirectory]; i.webkitdirectory = 1; r.push(i.webkitdirectory, i.outerHTML); i.webkitdirectory = 0; r.push(i.outerHTML); r.join()").unwrap(), "false,true,<input webkitdirectory=\"\">,<input>");
    // HTML Media Capture. Chrome has the property only on a phone.
    assert_eq!(h.page.eval("const j = det('input'); const q = [j.capture]; j.capture = 'user'; q.push(j.capture, j.outerHTML); q.join()").unwrap(), ",user,<input capture=\"user\">");
}
