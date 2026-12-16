//! The attack tests of an independent review of the top layer (`toplayer.rs`, `js/popover.js`, `js/toplayer.rs`): the
//! popovers, the dialogs, inert content, the commands of the buttons, and the close watchers.

mod common;

use common::{harness, Harness, PLAIN};
use std::time::Instant;

const START: &str = "<script>const $ = (s) => document.getElementById(s); let log = [];
const take = () => { const l = log; log = []; return l.join(' '); };
const tryIt = (f) => { try { return String(f()); } catch (e) { return e.name; } };</script>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{START}<body>{body}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn tasks(h: &mut Harness) {
    h.clock.advance(1.0);
    h.settle();
}

/// The events of a popover show and hide other popovers without an end: the calls end, and the page works on.
#[test]
fn the_listeners_show_and_hide_without_an_end() {
    let pops: String = (0..40).map(|i| format!("<div popover id=p{i}>p{i}</div>")).collect();
    let hook = |code: &str| format!("addEventListener('beforetoggle', (e) => {{ n++; {code} }}, true); addEventListener('toggle', (e) => {{ if (n++ < 2000) {{ {code} }} }}, true);");
    for (name, code) in [
        ("the next one", "const i = +e.target.id.slice(1); $('p' + (i + 1) % 40).showPopover();"),
        ("the same one", "e.target.togglePopover();"),
        ("a pair", "$(e.target.id === 'p0' ? 'p1' : 'p0').showPopover();"),
        ("only while it closes", "if (e.newState === 'closed') $(e.target.id === 'p0' ? 'p1' : 'p0').showPopover();"),
        ("a new element", "const d = document.createElement('div'); d.popover = e.target.popover === 'hint' ? 'auto' : 'hint'; document.body.append(d); d.showPopover();"),
        ("a dialog", "const d = document.createElement('dialog'); document.body.append(d); d.showModal();"),
        ("the attribute", "e.target.popover = e.target.popover === 'auto' ? 'hint' : 'auto';"),
        ("the removal", "const t = e.target, p = t.parentNode; t.remove(); if (p) p.append(t); t.showPopover();"),
    ] {
        let mut h = page(&pops);
        h.page.set_step_budget(5_000_000);
        eval(&mut h, &format!("globalThis.n = 0; {} ", hook(code)));
        let start = Instant::now();
        let _ = h.page.eval("try { $('p0').showPopover(); } catch (e) { log.push(e.name) } 0");
        for _ in 0..5 {
            tasks(&mut h);
        }
        let _ = h.page.eval("try { $('p0').hidePopover(); } catch (e) { log.push(e.name) } 0");
        let _ = h.page.eval("try { $('p1').showPopover(); $('p3').showPopover(); } catch (e) { log.push(e.name) } 0");
        h.key("Escape");
        h.click(5.0, 290.0);
        for _ in 0..5 {
            tasks(&mut h);
        }
        let errors: Vec<String> = h.page.take_log().into_iter().map(|l| l.text.chars().take(120).collect()).collect();
        assert!(start.elapsed().as_secs() < if cfg!(debug_assertions) { 600 } else { 30 } || std::env::var_os("GLORIA_GC_STRESS").is_some(), "{name}: {errors:?}");
        assert_eq!(eval(&mut h, "return 1 + 1"), "2", "{name}");
        h.page.check_incremental().unwrap();
    }
}

/// A popover that a listener shows while another one hides. The results are the results of Chrome.
#[test]
fn a_popover_that_shows_while_another_one_hides() {
    let mut h = page("<div id=h popover=hint>h</div><div id=p popover>p</div><div id=q popover>q</div>");
    for (first, second) in [("h", "q"), ("p", "q"), ("p", "h")] {
        let code = format!("const a = $('{first}'), b = $('{second}'); a.onbeforetoggle = (e) => {{ if (e.newState === 'closed') b.showPopover(); }};
            a.showPopover(); a.hidePopover(); a.onbeforetoggle = null; return document.querySelectorAll(':popover-open').length");
        assert_eq!(eval(&mut h, &code), "0", "{first} {second}");
    }
}

/// The time of an operation does not grow with the square of the number of the elements: a script controls it. The
/// numbers are the nodes that the operations read and the steps of the task, so a slow computer gives the same result.
#[test]
fn the_time_with_many_elements() {
    let fill = "for (var i = 0; i < N; i++) { var e = document.createElement('div'); e.id = 'x' + i; b.append(e); }";
    let target = format!("{fill}; var t = document.createElement('button'); b.append(t); t.setAttribute('popovertarget', 'x' + (N - 1)); $('x' + (N - 1)).popover = 'auto'");
    let removals = format!("{fill}; for (var i = 0; i < N; i++) {{ var e = document.createElement('div'); e.popover = 'manual'; b.append(e); e.showPopover(); }}");
    for (name, setup, body) in [
        ("the element of a button", target.as_str(), "for (var i = 0; i < N; i++) t.popoverTargetElement"),
        ("manual popovers", fill, "for (var i = 0; i < N; i++) { var e = b.children[i]; e.popover = 'manual'; e.showPopover(); }"),
        ("removals", removals.as_str(), "for (var i = 0; i < N; i++) b.firstElementChild.remove()"),
        ("open dialogs", "", "for (var i = 0; i < N; i++) { var e = document.createElement('dialog'); b.append(e); e.setAttribute('open', ''); }"),
        ("inert elements", "var at = b; for (var i = 0; i < N; i++) { var e = document.createElement('div'); if (i === 0) e.inert = true; e.tabIndex = 0; at.append(e); if (i < 400) at = e; }", ""),
        ("a modal dialog", "var at = b; for (var i = 0; i < N; i++) { var e = document.createElement('div'); e.tabIndex = 0; at.append(e); if (i < 400) at = e; } var d = document.createElement('dialog'); at.append(d)", "d.showModal()"),
    ] {
        let mut costs = Vec::new();
        let start = Instant::now();
        for n in [500, 4000] {
            let mut h = page("");
            h.page.eval(&format!("var N = {n}; var b = document.body; {setup}; 0")).unwrap();
            h.settle();
            let nodes = gloria::work::nodes();
            h.page.eval(&format!("{body}; 0")).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut cost = gloria::work::nodes() - nodes + h.page.dom().steps;
            h.settle();
            for action in ["click", "Tab", "Escape"] {
                match action {
                    "click" => h.click(5.0, 5.0),
                    key => h.key(key),
                }
                cost = cost.max(h.page.dom().steps);
            }
            costs.push(cost as f64);
        }
        assert!(costs[1] < costs[0] * 16.0, "{name}: {costs:?}");
        assert!(start.elapsed().as_secs() < 20 || std::env::var_os("GLORIA_GC_STRESS").is_some(), "{name}");
    }
}

#[test]
fn the_source_of_an_event_is_not_in_a_closed_shadow_tree() {
    let mut h = page("<div id=host></div><div id=p popover>p</div><dialog id=d>d</dialog>");
    let out = eval(&mut h, "const r = $('host').attachShadow({ mode: 'closed' }); r.innerHTML = '<button>b</button><button>c</button>'; const [b, c] = r.children;
        const out = [];
        for (const t of ['beforetoggle', 'toggle', 'command']) for (const el of [$('p'), $('d')]) el.addEventListener(t, (e) => { out.push(t + (e.source === $('host') ? ' host' : e.source === null ? ' null' : ' LEAK ' + e.source.tagName)); });
        b.popoverTargetElement = $('p'); c.commandForElement = $('d'); c.command = 'show-modal';
        b.click(); c.click(); globalThis.out = out; return out.join()");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return out.join()"), "beforetoggle host,command host,beforetoggle host,beforetoggle null,toggle host,toggle null", "{out}");
}

/// A subclass can have its own `destroy`.
#[test]
fn a_subclass_of_a_close_watcher() {
    let mut h = page("");
    let out = eval(&mut h, "class W extends CloseWatcher { destroy() { log.push('script'); } }
        const c = new AbortController(); c.abort(); const w = new W({ signal: c.signal }); w.onclose = () => log.push('close'); w.close(); return take()");
    assert_eq!(out, "");
}

/// The focus of a document is an element of that document, also if a script moves the element to another document or
/// calls a method of one document for an element of another one.
#[test]
fn the_focus_stays_in_its_document() {
    let mut h = page("<input id=i><div id=p popover><input id=q autofocus></div><iframe id=f srcdoc='<p>x</p><dialog id=e><input id=r></dialog>'></iframe>");
    h.settle();
    let active = "const active = () => [document.activeElement.id || document.activeElement.tagName, document.querySelectorAll(':focus').length].join();";
    assert_eq!(eval(&mut h, &format!("{active} $('i').focus(); $('p').showPopover(); return active()")), "q,1");
    // The popover gives the focus back to an element that moved.
    assert_eq!(eval(&mut h, &format!("{active} globalThis.fd = $('f').contentDocument; fd.body.append($('i')); $('p').hidePopover(); return active()")), "q,1");
    h.settle();
    assert_eq!(eval(&mut h, &format!("{active} return active()")), "BODY,0");
    assert_eq!(eval(&mut h, &format!("{active} HTMLElement.prototype.focus.call(fd.getElementById('i')); return active()")), "BODY,0");
    assert_eq!(eval(&mut h, &format!("{active} HTMLDialogElement.prototype.showModal.call(fd.getElementById('e')); return active() + fd.getElementById('e').open")), "BODY,0true");
    // The method of the frame gives the focus in the frame.
    assert_eq!(eval(&mut h, "fd.getElementById('e').close(); const i = fd.body.appendChild(fd.createElement('input')); i.id = 'n'; i.focus(); return fd.activeElement.id"), "n");
    h.text("abc");
    eval(&mut h, "$('f').remove()");
    h.page.gc();
    h.settle();
    h.key("Tab");
    h.key("Escape");
}

/// The Escape key closes the things of the page without an action of the user, and it is no such action.
#[test]
fn the_escape_key_is_no_activation_and_no_trap() {
    let mut h = page("<dialog id=d>d</dialog><p id=c>p</p>");
    eval(&mut h, "$('d').showModal(); $('d').oncancel = (e) => e.preventDefault()");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return $('d').open + ' ' + window.open('/x')"), "false null");
    // After one action of the user, the page can keep the dialog for one press.
    eval(&mut h, "$('d').showModal()");
    h.click(5.0, 290.0);
    h.key("Escape");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return $('d').open"), "false");
    // A new dialog for each close: each press closes one, and the keys after the dialogs go to the page.
    eval(&mut h, "globalThis.keys = 0; addEventListener('keydown', () => keys++); $('d').onclose = () => $('d').showModal(); $('d').showModal()");
    for _ in 0..5 {
        h.key("Escape");
        tasks(&mut h);
    }
    eval(&mut h, "$('d').onclose = null");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return $('d').open + ',' + keys"), "false,6");
}

/// The incremental update after random changes of the attributes and the calls.
#[test]
fn random_changes_of_the_top_layer() {
    let body: String = (0..12)
        .map(|i| match i % 4 {
            0 => format!("<div id=n{i} popover>x<button popovertarget=n{}>b</button>", (i + 1) % 12),
            1 => format!("<dialog id=n{i}>x<input>"),
            2 => format!("<div id=n{i}>x<button>b</button>"),
            _ => format!("<details id=n{i}><summary>s</summary>x"),
        })
        .collect::<String>()
        + &(0..12).rev().map(|i| ["</div>", "</dialog>", "</div>", "</details>"][i % 4]).collect::<String>();
    let css = "<style>:popover-open { color: red } :modal { color: blue } dialog:not([open]) + p, [inert] b { color: green } ::backdrop { background: #0003 } :focus { outline: 1px solid }</style>";
    let mut h = page(&format!("{css}{body}"));
    let mut seed = 12345u32;
    let mut next = |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    for step in 0..400 {
        let (n, to) = (next(12), next(12));
        let code = [
            "n.toggleAttribute('open')",
            "n.toggleAttribute('inert')",
            "n.setAttribute('popover', ['auto', 'hint', 'manual'][step % 3])",
            "n.removeAttribute('popover')",
            "n.showPopover()",
            "n.hidePopover()",
            "n.showModal()",
            "n.close()",
            "n.remove(); if (!n.contains(to)) to.append(n)",
            "n.requestClose()",
        ][next(10) as usize];
        eval(&mut h, &format!("const step = {step}; const all = globalThis.all ??= Array.from({{ length: 12 }}, (_, i) => $('n' + i)); const n = all[{n}], to = all[{to}]; tryIt(() => {{ {code} }});"));
        match next(6) {
            0 => h.key("Escape"),
            1 => h.key("Tab"),
            2 => h.click(next(300) as f32, next(300) as f32),
            _ => {}
        }
        tasks(&mut h);
        h.page.check_incremental().unwrap_or_else(|e| panic!("{step} {code} {n} {to}: {e}"));
        if step % 50 == 0 {
            h.page.gc();
        }
    }
}

/// A popover or a dialog with a backdrop in a document above the limit of the layout shows nothing, and the page works.
#[test]
fn the_backdrops_are_in_the_limit_of_the_layout() {
    let mut h = page("");
    h.page.set_layout_limit(4 << 20);
    eval(&mut h, "for (let i = 0; i < 20000; i++) { const e = document.createElement('div'); e.popover = 'manual'; document.body.append(e); e.showPopover(); }");
    h.settle();
    assert!(h.page.layout_memory().0 <= 4 << 20, "{:?}", h.page.layout_memory());
    let out = h.page.take_events().iter().any(|e| matches!(e, gloria::navigate::PageEvent::OutOfMemory { .. }));
    assert!(out, "the page reports the limit");
}

/// The members of the new interfaces with a `this` value and arguments of another type: each gives an error of
/// JavaScript or does nothing, and no event is trusted at a target that a script selected.
#[test]
fn the_members_with_another_this() {
    let mut h = page("<input id=i type=file><div id=p popover>p</div><dialog id=d></dialog><button id=b>b</button><iframe id=f srcdoc='<p id=q>q'></iframe>");
    h.settle();
    let out = eval(&mut h, "const names = ['HTMLElement', 'HTMLDialogElement', 'HTMLButtonElement', 'HTMLInputElement', 'CloseWatcher', 'ToggleEvent', 'CommandEvent', 'DragEvent', 'DataTransfer', 'DataTransferItem', 'DataTransferItemList', 'FileList'];
        const things = () => [undefined, null, 1, {}, window, document, document.createTextNode('t'), document.createDocumentFragment(), document.createElementNS('http://www.w3.org/2000/svg', 'svg'),
            document.createElement('p'), $('p'), $('d'), $('i'), new Event('x'), new DataTransfer(), new EventTarget(), $('f').contentDocument.getElementById('q'), frames[0], Object.create(HTMLDialogElement.prototype), Object.prototype];
        let trusted = 0, calls = 0;
        for (const t of [window, document, $('p'), $('d')]) for (const k of ['toggle', 'beforetoggle', 'command', 'cancel', 'close', 'drop', 'dragstart']) t.addEventListener(k, (e) => { if (e.isTrusted && !(e.target instanceof HTMLElement)) trusted++; });
        for (const name of names) for (const [key, d] of Object.entries(Object.getOwnPropertyDescriptors(window[name].prototype))) {
            if (key === 'constructor' || key === 'click' || key === 'innerText' || key === 'outerText') continue;
            for (const that of things()) for (const f of [d.get, d.set, typeof d.value === 'function' ? d.value : undefined]) {
                if (f === undefined) continue;
                for (const arg of things()) { calls++; try { f.call(that, arg, arg); } catch (e) { if (!(e instanceof Error || e instanceof DOMException || e instanceof frames[0].DOMException)) throw e; } if (d.get === f) break; }
            }
        }
        return [trusted, calls > 10000, tryIt(() => HTMLDialogElement.prototype.showModal.call($('p'))), tryIt(() => CloseWatcher.prototype.close.call({})), tryIt(() => Object.hasOwn(Object.prototype, 'open'))].join()");
    assert_eq!(out, "0,true,TypeError,TypeError,false");
    h.settle();
    tasks(&mut h);
    h.page.gc();
    h.page.check_incremental().unwrap();
}
