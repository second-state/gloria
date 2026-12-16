//! Form-associated custom elements and `ElementInternals` (HTML Standard, section 4.13.7): `attachInternals`, the
//! submission value, the validity, the form owner, the disabled state, the reactions of a form, custom states,
//! and the bindings against a script that changes the built-in objects.

mod common;

use common::{harness, Harness, ORIGIN, PLAIN};
use gloria::forms;
use gloria::navigate::PageEvent;
use gloria::net::form::name_value_pairs;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A form-associated custom element that writes each reaction to `log`. `value` sets the submission value, and
/// `invalid` sets a validity flag.
const FIELD: &str = "<script>
  window.log = [];
  class XField extends HTMLElement {
    static formAssociated = true;
    constructor() { super(); this.internals = this.attachInternals(); }
    set value(v) { this.internals.setFormValue(v); }
    set invalid(on) { on ? this.internals.setValidity({ valueMissing: true }, 'Fill in ' + this.id) : this.internals.setValidity({}); }
    formAssociatedCallback(form) { log.push(this.id + ' form ' + (form && form.id)); }
    formDisabledCallback(disabled) { log.push(this.id + ' disabled ' + disabled); }
    formResetCallback() { log.push(this.id + ' reset'); this.internals.setFormValue('reset'); }
  }
  customElements.define('x-field', XField);
</script>";

fn page(body: &str) -> Harness {
    let h = harness(&format!("{PLAIN}{FIELD}{body}"));
    h.net.take_requests();
    h
}

fn pairs(h: &Harness, form: &str) -> Vec<(String, String)> {
    name_value_pairs(&forms::entry_list(h.page.dom(), h.id(form), None, (0, 0)))
}

#[test]
fn attach_internals_checks_the_element() {
    let mut h = page("");
    let out = eval(
        &mut h,
        "const name = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };
         class Plain extends HTMLElement {}
         customElements.define('x-plain', Plain);
         class Closed extends HTMLElement { static disabledFeatures = ['internals']; }
         customElements.define('x-closed', Closed);
         const early = document.createElement('x-later');
         const withIs = document.createElement('x-later2', { is: 'x-other' });
         class Later extends HTMLElement {}
         customElements.define('x-later2', Later);
         customElements.upgrade(withIs);
         const plain = new Plain();
         const first = name(() => plain.attachInternals());
         return [
           name(() => document.createElement('div').attachInternals()),
           name(() => early.attachInternals()),
           name(() => new Closed().attachInternals()),
           first,
           name(() => plain.attachInternals()),
           name(() => withIs.attachInternals()),
           name(() => HTMLElement.prototype.attachInternals.call({})),
           name(() => new ElementInternals()),
           name(() => document.createElement('x-field').internals.form),
           name(() => new Plain().attachInternals().form),
           name(() => new Plain().attachInternals().setFormValue('x')),
           new Plain().attachInternals().states.add('a').has('a'),
           Object.prototype.toString.call(document.createElement('x-field').internals),
         ];",
    );
    assert_eq!(
        out,
        r#"["NotSupportedError","NotSupportedError","NotSupportedError","ok","NotSupportedError","NotSupportedError","TypeError","TypeError","ok","NotSupportedError","NotSupportedError",true,"[object ElementInternals]"]"#
    );
}

#[test]
fn the_parser_upgrades_an_element_in_a_form() {
    let mut h = page("<form id=f><fieldset disabled><x-field id=a name=a></x-field></fieldset></form>");
    assert_eq!(eval(&mut h, "return log;"), r#"["a form f","a disabled true"]"#);
    assert_eq!(
        eval(&mut h, "const a = document.getElementById('a'); return [a.internals.form.id, a.internals.willValidate, a.matches(':disabled'), [...document.getElementById('f').elements].map((e) => e.id)];"),
        r#"["f",false,true,["","a"]]"#
    );
}

#[test]
fn the_submission_value_goes_into_the_entry_list() {
    let mut h = page(
        "<form id=f action=/go method=post enctype=multipart/form-data>
           <input name=before value=1>
           <x-field id=text name=t></x-field>
           <x-field id=file name=up></x-field>
           <x-field id=data name=ignored></x-field>
           <x-field id=none name=n></x-field>
           <x-field id=noname></x-field>
           <x-field id=off name=off disabled></x-field>
           <button id=go>Go</button>
         </form>",
    );
    eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         $('text').value = 'hello';
         $('file').value = new File(['bytes'], 'a.txt', { type: 'text/plain' });
         const data = new FormData(); data.append('d1', 'x'); data.append('d2', new File(['z'], 'z.bin'));
         $('data').value = data;
         data.append('later', 'not in the value');
         $('none').value = null;
         $('noname').value = 'no name';
         $('off').value = 'disabled';
         return 0;",
    );
    let expect: Vec<(String, String)> =
        [("before", "1"), ("t", "hello"), ("up", "a.txt"), ("d1", "x"), ("d2", "z.bin")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(pairs(&h, "f"), expect);
    assert_eq!(
        eval(&mut h, "return [...new FormData(document.getElementById('f'))].map(([k, v]) => k + '=' + (typeof v === 'string' ? v : v.name + ':' + v.type + ':' + v.size));"),
        r#"["before=1","t=hello","up=a.txt:text/plain:5","d1=x","d2=z.bin::1"]"#
    );
    h.click_id("go");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    let body = String::from_utf8_lossy(&requests[0].body).to_string();
    for part in ["name=\"t\"\r\n\r\nhello\r\n", "name=\"up\"; filename=\"a.txt\"\r\nContent-Type: text/plain\r\n\r\nbytes\r\n", "name=\"d1\"\r\n\r\nx\r\n"] {
        assert!(body.contains(part), "{part:?} is not in {body:?}");
    }
    assert!(!body.contains("later") && !body.contains("disabled") && !body.contains("no name"), "{body}");
}

#[test]
fn a_validity_flag_blocks_the_submission() {
    let mut h = page(
        "<form id=f action=/go>
           <x-field id=a name=a></x-field>
           <x-field id=b name=b><input id=inner></x-field>
           <button id=go>Go</button>
         </form>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const a = $('a').internals;
         a.setFormValue('1');
         const name = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };
         const errors = [name(() => a.setValidity({ tooLong: true })), name(() => a.setValidity({ tooLong: true }, '')),
           name(() => a.setValidity({ tooLong: true }, 'm', document.body)), name(() => a.setValidity({}, '', {}))];
         window.invalid = 0;
         $('a').addEventListener('invalid', () => invalid++);
         a.setValidity({ rangeOverflow: true, customError: true }, 'Too large');
         const v = a.validity;
         return [errors, v.rangeOverflow, v.customError, v.valid, v.valueMissing, a.validationMessage, a.willValidate, a.checkValidity(), invalid,
           $('f').checkValidity(), invalid];",
    );
    assert_eq!(out, r#"[["TypeError","TypeError","NotFoundError","TypeError"],true,true,false,false,"Too large",true,false,1,false,2]"#);
    h.page.take_events();
    h.click_id("go");
    assert!(h.net.take_requests().is_empty());
    let a = h.id("a");
    assert!(
        h.page.take_events().iter().any(|e| matches!(e, PageEvent::ValidationFailed { node, problem: forms::ValidationProblem::RangeOverflow, message } if *node == a && message == "Too large")),
    );
    assert_eq!(h.page.validation_message().map(|(n, m)| (n, m.to_string())), Some((a, "Too large".to_string())));
    assert_eq!(eval(&mut h, "return invalid;"), "3");

    // The anchor gets the focus.
    eval(&mut h, "const $ = (id) => document.getElementById(id); $('a').invalid = false; $('b').invalid = true; $('b').internals.setValidity({ badInput: true }, 'Bad', $('inner')); return 0;");
    h.click_id("go");
    assert!(h.net.take_requests().is_empty());
    assert_eq!(h.page.validation_message().map(|(n, m)| (n, m.to_string())), Some((h.id("inner"), "Bad".to_string())));
    assert_eq!(eval(&mut h, "return document.activeElement.id;"), r#""inner""#);

    // A valid element does not block the submission, and `readonly` bars an element.
    eval(&mut h, "document.getElementById('b').setAttribute('readonly', ''); return 0;");
    h.click_id("go");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, format!("{ORIGIN}/go?a=1"));
}

#[test]
fn reset_calls_the_reset_callbacks_after_the_reset() {
    let mut h = page(
        "<form id=f action=/go>
           <x-field id=a name=a></x-field>
           <input id=text name=t value=start>
           <x-field id=b name=b></x-field>
           <input type=reset id=r>
         </form>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         log.length = 0;
         $('text').value = 'changed';
         $('f').addEventListener('reset', () => log.push('event'));
         $('f').reset();
         log.push('after reset() ' + $('text').value);
         return log;",
    );
    assert_eq!(out, r#"["event","a reset","b reset","after reset() start"]"#);
    eval(&mut h, "log.length = 0; return 0;");
    h.click_id("r");
    assert_eq!(eval(&mut h, "return log;"), r#"["event","a reset","b reset"]"#);
    assert_eq!(pairs(&h, "f"), [("a", "reset"), ("t", "start"), ("b", "reset")].map(|(a, b)| (a.to_string(), b.to_string())));
}

#[test]
fn a_disabled_fieldset_disables_the_element() {
    let mut h = page(
        "<style>x-field { display: block; color: rgb(0, 0, 255) } x-field:disabled { color: rgb(255, 0, 0) }</style>
         <form id=f><fieldset id=set><legend id=leg><x-field id=inlegend name=l></x-field></legend><x-field id=a name=a></x-field></fieldset></form>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         $('a').value = 'v'; $('inlegend').value = 'w';
         log.length = 0;
         $('set').disabled = true;
         const during = log.slice();
         const style = getComputedStyle($('a')).color;
         const legendStyle = getComputedStyle($('inlegend')).color;
         const entries = [...new FormData($('f'))].map(([k]) => k);
         $('set').insertBefore(document.createElement('legend'), $('leg'));
         const moved = log.slice();
         $('set').disabled = false;
         $('a').setAttribute('disabled', '');
         return [during, style, legendStyle, entries, moved, log, $('a').internals.willValidate];",
    );
    assert_eq!(
        out,
        r#"[["a disabled true"],"rgb(255, 0, 0)","rgb(0, 0, 255)",["l"],["a disabled true","inlegend disabled true"],["a disabled true","inlegend disabled true","inlegend disabled false","a disabled false","a disabled true"],false]"#
    );
}

#[test]
fn the_form_owner_changes_with_the_tree_and_the_form_attribute() {
    let mut h = page("<form id=one></form><form id=two></form><div id=box></div>");
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const el = document.createElement('x-field');
         el.id = 'x';
         $('one').appendChild(el);
         const inOne = log.length;
         $('two').appendChild(el);
         $('box').appendChild(el);
         el.setAttribute('form', 'one');
         $('one').id = 'renamed';
         $('two').id = 'one';
         el.removeAttribute('form');
         const detached = document.createElement('form');
         detached.id = 'detached';
         detached.appendChild(el);
         return [inOne, log, el.internals.form === detached];",
    );
    assert_eq!(
        out,
        r#"[1,["x form one","x form null","x form two","x form null","x form one","x form null","x form one","x form null","x form detached"],true]"#
    );
}

/// A callback of a script changes the tree while the page submits a form: the reactions run after the function of
/// the DOM, and the submission reads the tree after them.
#[test]
fn a_callback_that_changes_the_tree_during_submission() {
    let mut h = page(
        "<form id=f action=/go><x-field id=a name=a></x-field><button id=go>Go</button></form><form id=other></form>
         <script>
           class XMover extends HTMLElement {
             static formAssociated = true;
             constructor() { super(); this.internals = this.attachInternals(); this.internals.setFormValue('m'); }
             formAssociatedCallback(form) {
               log.push('mover ' + (form && form.id));
               if (form && form.id === 'other') {
                 // Back into the first form, with a new value and a new sibling.
                 document.getElementById('f').prepend(this);
                 this.internals.setFormValue('back');
                 const extra = document.createElement('x-field');
                 extra.setAttribute('name', 'extra');
                 extra.id = 'e';
                 extra.value = 'e';
                 document.getElementById('f').append(extra);
               }
             }
           }
           customElements.define('x-mover', XMover);
           document.getElementById('a').value = 'first';
           document.getElementById('f').addEventListener('submit', () => {
             const m = document.createElement('x-mover');
             m.setAttribute('name', 'm');
             document.getElementById('other').appendChild(m);
             document.getElementById('a').remove();
             // The reactions ran before the listener returns. The page navigates after the submission.
             console.log(log.join('|'));
           });
         </script>",
    );
    h.page.take_log();
    h.click_id("go");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, format!("{ORIGIN}/go?m=back&extra=e"));
    let log: Vec<String> = h.page.take_log().into_iter().map(|e| e.text).collect();
    // A move is a removal and an insertion: the element gets `null` between the two forms.
    assert_eq!(log, ["a form f|mover other|mover null|mover f|e form f|a form null"]);
}

#[test]
fn custom_states_match_the_state_pseudo_class() {
    let mut h = page(
        "<style>x-field { display: block; color: rgb(0, 0, 0) } x-field:state(on) { color: rgb(0, 128, 0) } x-field:state(on) + p { color: rgb(1, 2, 3) }</style>
         <x-field id=a></x-field><p id=p>p</p>",
    );
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const states = $('a').internals.states;
         const color = () => getComputedStyle($('a')).color + ' ' + getComputedStyle($('p')).color;
         const before = color();
         states.add('on'); states.add('other'); states.add('on');
         const on = [color(), $('a').matches(':state(on)'), $('a').matches(':state(ON)'), states.size, [...states], [...states.entries()][0]];
         const seen = []; states.forEach(function (v, k, set) { seen.push(v + k + (set === states) + (this === seen)); }, seen);
         states.delete('on');
         const off = [color(), states.has('on'), states.delete('on')];
         states.clear();
         return [before, on, seen, off, states.size, $('a').internals.states === states, CustomStateSet.prototype.keys === CustomStateSet.prototype.values];",
    );
    assert_eq!(
        out,
        r#"["rgb(0, 0, 0) rgb(0, 0, 0)",["rgb(0, 128, 0) rgb(1, 2, 3)",true,false,2,["on","other"],["on","on"]],["onontruetrue","otherothertruetrue"],["rgb(0, 0, 0) rgb(0, 0, 0)",false,false],0,true,true]"#
    );
}

#[test]
fn labels_and_the_elements_of_a_form() {
    let mut h = page("<form id=f><label id=l1 for=a>A</label><label id=l2>B <x-field id=a name=a></x-field></label><input id=i name=a></form>");
    assert_eq!(
        eval(&mut h, "const $ = (id) => document.getElementById(id); return [[...$('a').internals.labels].map((l) => l.id), $('l2').control.id, $('f').elements.length, [...$('f').elements.a].map((e) => e.id), $('f').elements[0].id];"),
        r#"[["l1","l2"],"a",2,["a","i"],"a"]"#
    );
}

/// A script changes `Object.prototype`, `FormData.prototype`, `File.prototype`, `Set.prototype`, and the methods of
/// the element. The bindings read the values that the script gave, not the changed functions.
#[test]
fn a_script_that_changes_the_built_in_objects_does_not_change_the_bindings() {
    let mut h = page("<form id=f action=/go method=post enctype=multipart/form-data><x-field id=a name=a></x-field><x-field id=b name=b></x-field><button id=go>Go</button></form>");
    let out = eval(
        &mut h,
        "const $ = (id) => document.getElementById(id);
         const data = new FormData();
         data.append('k', 'v');
         const file = new File(['abc'], 'real.txt');
         Object.defineProperty(file, 'name', { value: 'own.txt' });
         for (const k of ['valueMissing', 'badInput', 'customError', 'tooLong', 'name', 'type', 'size', 'form', 'formAssociated', 'disabled']) {
           Object.defineProperty(Object.prototype, k, { get() { throw new Error('read ' + k); }, set() { throw new Error('write ' + k); }, configurable: true });
         }
         FormData.prototype.entries = function* () { yield ['evil', 'x']; };
         FormData.prototype[Symbol.iterator] = FormData.prototype.entries;
         Object.defineProperty(File.prototype, 'name', { get() { return 'evil'; } });
         Object.defineProperty(Blob.prototype, 'type', { get() { return 'evil/type'; } });
         Set.prototype.add = function () { throw new Error('Set.add'); };
         Set.prototype.has = function () { return true; };
         Array.prototype.push = function () { throw new Error('push'); };
         $('a').checkValidity = () => { throw new Error('own checkValidity'); };
         $('a').internals.setFormValue(data);
         $('b').internals.setFormValue(file);
         $('b').internals.states.add('s');
         // A dictionary of the script sees its prototype (Web IDL): the dictionaries here have none.
         $('a').internals.setValidity({ __proto__: null, customError: true }, 'm');
         const checked = $('f').checkValidity();
         $('a').internals.setValidity({ __proto__: null });
         return [checked, $('b').matches(':state(s)'), $('b').internals.states.has('t'), $('f').checkValidity()];",
    );
    assert_eq!(out, "[false,true,false,true]");
    h.click_id("go");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    let body = String::from_utf8_lossy(&requests[0].body).to_string();
    assert!(body.contains("name=\"k\"\r\n\r\nv\r\n"), "{body}");
    assert!(body.contains("name=\"b\"; filename=\"real.txt\"\r\nContent-Type: application/octet-stream\r\n\r\nabc\r\n"), "{body}");
    assert!(!body.contains("evil"), "{body}");
}


/// The checks of the form owner run in an algorithm of the tree. They read the node type from Rust: a getter of a
/// script on a node does not run there.
#[test]
fn the_checks_of_the_form_owner_run_no_getter_of_a_script() {
    let mut h = page("<form id=f></form>");
    let out = eval(
        &mut h,
        "let ran = 0;
         const p = document.createElement('p');
         Object.defineProperty(p, 'nodeType', { get() { ran++; return 1; } });
         p.appendChild(document.createElement('x-field'));
         document.getElementById('f').appendChild(p);
         p.remove();
         return [ran, log.slice(-2)];",
    );
    assert_eq!(out, r#"[0,[" form f"," form null"]]"#);
}
