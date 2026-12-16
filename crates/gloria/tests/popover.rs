//! The top layer (HTML Standard, section 6.12 and CSS Positioned Layout 4): popovers, the light dismiss, the Escape
//! key, the commands of the buttons, the `CloseWatcher`, and the paint order. The expected logs of the events are the
//! logs of Chrome 159.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::dom::DomTree;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Runs the tasks that wait: the `toggle` events.
fn tasks(h: &mut Harness) {
    h.clock.advance(1.0);
    h.settle();
}

const PAGE: &str = "<style>button{position:absolute;top:0;width:40px;height:20px}div[popover]{margin:0;border:0;padding:0;width:80px;height:60px}</style>
<button id=b popovertarget=p style='left:0'>b</button><button id=bh popovertarget=p popovertargetaction=hide style='left:50px'>h</button>
<div id=o style='position:absolute;left:0;top:200px;width:80px;height:40px'>out</div>
<div id=p popover style='left:0;top:50px'><button id=pi popovertarget=q>in</button></div>
<div id=q popover style='left:100px;top:50px'>q</div><div id=h popover=hint style='left:200px;top:50px'>h</div>
<div id=m popover=manual style='left:300px;top:50px'>m</div>
<script>
const $ = (s) => document.getElementById(s); let log = [];
const name = (n) => n && n.id;
for (const t of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click', 'beforetoggle', 'toggle']) document.addEventListener(t, (e) =>
  log.push(t + '@' + name(e.target) + (e.newState ? ':' + e.oldState + '>' + e.newState + ':' + name(e.source) + ':' + e.cancelable : '')), true);
const take = () => { const l = log; log = []; return l.join(' '); };
const open = () => ['p', 'q', 'h', 'm'].filter((i) => $(i)?.matches(':popover-open')).join('');
</script>";

fn page() -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{PAGE}"))
}

#[test]
fn a_popover_has_no_box_until_it_shows() {
    let mut h = page();
    assert!(h.page.dom().layout_rect(h.id("p")).is_none());
    assert_eq!(eval(&mut h, "$('p').showPopover(); return open()"), "\"p\"");
    h.settle();
    let r = h.rect("p");
    assert_eq!((r.x, r.y, r.width, r.height), (0.0, 50.0, 80.0, 60.0));
    assert_eq!(h.page.hit_test(5.0, 100.0), Some(h.id("p")));
    assert_eq!(eval(&mut h, "return take()"), r#""beforetoggle@p:closed>open:null:true toggle@p:closed>open:null:false""#);
    assert_eq!(eval(&mut h, "$('p').hidePopover(); return open()"), "\"\"");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return take()"), r#""beforetoggle@p:open>closed:null:false toggle@p:open>closed:null:false""#);
    assert!(h.page.dom().layout_rect(h.id("p")).is_none());
    h.page.check_incremental().unwrap();
}

#[test]
fn the_styles_of_the_user_agent() {
    let mut h = harness("<!doctype html><style>body{margin:0;font-size:20px;line-height:20px}</style><div id=p popover>0123</div>");
    eval(&mut h, "document.getElementById('p').showPopover()");
    h.settle();
    assert_eq!(
        eval(&mut h, "const s = getComputedStyle(document.getElementById('p')); return [s.position, s.borderTopWidth, s.borderTopStyle, s.paddingTop, s.overflowY, s.display, s.backgroundColor, s.top]"),
        r#"["fixed","3px","solid","5px","auto","block","rgb(255, 255, 255)","0px"]"#
    );
    // The popover is in the center of the viewport (400 x 300): 4 characters, and the padding and the border.
    let r = h.rect("p");
    assert_eq!((r.width, r.height, r.x, r.y), (56.0, 36.0, 172.0, 132.0));
    assert_eq!(eval(&mut h, "const s = getComputedStyle(document.getElementById('p'), '::backdrop'); return [s.display, s.position, s.backgroundColor, s.pointerEvents]"), r#"["block","fixed","rgba(0, 0, 0, 0)","none"]"#);
}

#[test]
fn an_auto_popover_closes_the_others() {
    let mut h = page();
    assert_eq!(eval(&mut h, "$('p').showPopover(); $('q').showPopover(); return open()"), "\"q\"");
    // The source is in the open popover: the new one is nested.
    assert_eq!(eval(&mut h, "$('q').hidePopover(); $('p').showPopover(); $('q').showPopover({ source: $('pi') }); return open()"), "\"pq\"");
    assert_eq!(eval(&mut h, "$('h').showPopover(); return open()"), "\"pqh\"");
    // One event stands for the changes before it.
    eval(&mut h, "take()");
    tasks(&mut h);
    assert_eq!(
        eval(&mut h, "return take()"),
        r#""toggle@p:closed>open:null:false toggle@q:open>open:pi:false toggle@h:closed>open:null:false""#.replace("q:open", "q:closed")
    );
    assert_eq!(eval(&mut h, "$('m').showPopover(); $('p').hidePopover(); return open()"), "\"m\"");
    assert_eq!(eval(&mut h, "$('h').showPopover(); $('p').showPopover(); return open()"), "\"pm\"");
}

#[test]
fn a_button_shows_and_hides_its_popover() {
    let mut h = page();
    h.click_id("b");
    tasks(&mut h);
    assert_eq!(
        eval(&mut h, "return take() + '|' + open() + '|' + name(document.activeElement)"),
        r#""pointerdown@b mousedown@b pointerup@b mouseup@b click@b beforetoggle@p:closed>open:b:true toggle@p:closed>open:b:false|p|b""#
    );
    // A press on the button of the popover does not dismiss it: the click hides it.
    h.click_id("b");
    tasks(&mut h);
    assert_eq!(
        eval(&mut h, "return take() + '|' + open()"),
        r#""pointerdown@b mousedown@b pointerup@b mouseup@b click@b beforetoggle@p:open>closed:b:false toggle@p:open>closed:b:false|""#
    );
    h.click_id("bh");
    assert_eq!(eval(&mut h, "return open()"), "\"\"");
}

#[test]
fn a_press_outside_closes_the_popovers() {
    let mut h = page();
    eval(&mut h, "$('p').showPopover(); $('q').showPopover({ source: $('pi') }); $('m').showPopover()");
    tasks(&mut h);
    eval(&mut h, "take()");
    // A press in the first popover closes the second one.
    h.click(60.0, 100.0);
    assert_eq!(eval(&mut h, "return open()"), "\"pm\"");
    tasks(&mut h);
    eval(&mut h, "take()");
    h.click_id("o");
    tasks(&mut h);
    assert_eq!(
        eval(&mut h, "return take() + '|' + open()"),
        r#""pointerdown@o mousedown@o pointerup@o mouseup@o beforetoggle@p:open>closed:null:false click@o toggle@p:open>closed:null:false|m""#
    );
}

#[test]
fn the_escape_key_closes_the_last_popover() {
    let mut h = page();
    // Each popover of the test needs an action of the user for a group of its own.
    h.click_id("b");
    h.page.check_incremental().unwrap();
    h.click_id("pi");
    assert_eq!(eval(&mut h, "return open()"), "\"pq\"");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return open()"), "\"p\"");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return open() + name(document.activeElement)"), "\"b\"");
    eval(&mut h, "$('m').showPopover()");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return open()"), "\"m\"");
    // Popovers that a script opened without an action of the user are in one group.
    let mut h = page();
    eval(&mut h, "$('p').showPopover(); $('h').showPopover()");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return open()"), "\"\"");
}

#[test]
fn a_listener_of_beforetoggle_can_refuse() {
    let mut h = page();
    assert_eq!(eval(&mut h, "$('p').onbeforetoggle = (e) => e.preventDefault(); $('p').showPopover(); return open()"), "\"\"");
    // A listener that removes the element.
    assert_eq!(eval(&mut h, "$('p').onbeforetoggle = () => $('p').remove(); try { $('p').showPopover(); return 'none'; } catch (e) { return e.name; }"), "\"InvalidStateError\"");
    // A listener that shows and hides the popover again does not loop.
    assert_eq!(eval(&mut h, "$('q').onbeforetoggle = (e) => { try { $('q').togglePopover(); } catch {} }; $('q').showPopover(); $('q').onbeforetoggle = null; return open()"), "\"q\"");
    // A popover that shows while another one hides goes away too, as in Chrome.
    assert_eq!(eval(&mut h, "$('q').hidePopover(); $('h').onbeforetoggle = (e) => { if (e.newState === 'closed') $('q').showPopover(); }; $('h').showPopover(); $('h').hidePopover(); return open()"), "\"\"");
}

#[test]
fn the_attribute_hides_the_popover_and_the_removal_too() {
    let mut h = page();
    assert_eq!(eval(&mut h, "$('p').showPopover(); take(); $('p').setAttribute('popover', 'AUTO'); const a = open(); $('p').setAttribute('popover', 'manual'); return [a, open(), take()]"),
        r#"["p","","beforetoggle@p:open>closed:null:false"]"#);
    assert_eq!(eval(&mut h, "$('p').showPopover(); $('p').removeAttribute('popover'); return [open(), getComputedStyle($('p')).display]"), r#"["","block"]"#);
    tasks(&mut h);
    // An element that goes away gets no events, and the popovers over it close.
    assert_eq!(
        eval(&mut h, "$('p').setAttribute('popover', ''); $('p').showPopover(); $('q').showPopover({ source: $('pi') }); take(); const p = $('p'); p.remove(); const r = [open2(p), open2($('q')), take()]; document.body.append(p); return [...r, open2(p)]; function open2(e) { return e.matches(':popover-open'); }"),
        r#"[false,false,"",false]"#
    );
    h.settle();
    h.page.check_incremental().unwrap();
}

#[test]
fn the_errors_and_the_attributes() {
    let mut h = page();
    assert_eq!(
        eval(
            &mut h,
            "const r = []; const t = (f) => { try { r.push(String(f())); } catch (e) { r.push(e.name); } };
             const u = document.createElement('div'); t(() => u.showPopover()); t(() => u.popover); u.popover = 'auto';
             t(() => u.showPopover()); t(() => u.hidePopover()); t(() => u.togglePopover(false)); t(() => $('p').togglePopover()); t(() => $('p').showPopover());
             t(() => $('p').togglePopover(true)); t(() => $('p').togglePopover({ force: false })); t(() => { u.popover = null; return u.popover; });
             t(() => { u.popover = 'zzz'; return u.popover + u.getAttribute('popover'); }); t(() => $('bh').popoverTargetAction + $('b').popoverTargetAction);
             t(() => name($('b').popoverTargetElement)); t(() => { $('b').popoverTargetElement = $('h'); return $('b').getAttribute('popovertarget') + name($('b').popoverTargetElement); });
             t(() => { $('b').popoverTargetElement = null; return $('b').getAttribute('popovertarget'); }); t(() => { $('b').popoverTargetElement = 5; });
             t(() => HTMLElement.prototype.showPopover.call({})); t(() => HTMLElement.prototype.showPopover.call(document.createElementNS('http://www.w3.org/2000/svg', 'g')));
             return r"
        ),
        r#"["NotSupportedError","null","InvalidStateError","undefined","InvalidStateError","true","undefined","true","false","null","manualzzz","hidetoggle","p","h","null","TypeError","TypeError","TypeError"]"#
    );
}

#[test]
fn the_commands_of_a_button() {
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<div id=p popover>p</div><dialog id=d>d</dialog><form id=f><button id=a commandfor=p command=Toggle-Popover>a</button></form><script>
         const $ = (s) => document.getElementById(s); const log = []; $('f').onsubmit = (e) => {{ log.push('submit'); e.preventDefault(); }};
         for (const id of ['p', 'd']) $(id).addEventListener('command', (e) => log.push([id, e.command, e.source.id, e.cancelable, e.bubbles, e.composed, e instanceof CommandEvent].join()));</script>"
    ));
    let run = "const b = $('a'); const go = (c, t) => { b.setAttribute('command', c); b.setAttribute('commandfor', t); log.length = 0; b.click(); return [log.join('|'), $('p').matches(':popover-open'), $('d').open, $('d').matches(':modal')].join(); };";
    // A button of a form with a command and without a type does nothing.
    assert_eq!(eval(&mut h, "$('a').click(); return [log.length, $('a').type, $('p').matches(':popover-open')]"), r#"[0,"button",false]"#);
    assert_eq!(eval(&mut h, &format!("{run} b.type = 'button'; return [go('Toggle-Popover', 'p'), go('toggle-popover', 'p'), go('show-popover', 'p'), go('hide-popover', 'p')]")),
        r#"["p,toggle-popover,a,true,false,true,true,true,false,false","p,toggle-popover,a,true,false,true,true,false,false,false","p,show-popover,a,true,false,true,true,true,false,false","p,hide-popover,a,true,false,true,true,false,false,false"]"#);
    assert_eq!(eval(&mut h, &format!("{run} b.value = 'v'; return [go('show-modal', 'd'), go('close', 'd'), $('d').returnValue, go('show-modal', 'p'), go('--mine', 'p'), go('other', 'p'), b.command]")),
        r#"["d,show-modal,a,true,false,true,true,false,true,true","d,close,a,true,false,true,true,false,false,false","v",",false,false,false","p,--mine,a,true,false,true,true,false,false,false",",false,false,false",""]"#);
    // A listener can cancel the command.
    assert_eq!(eval(&mut h, &format!("{run} $('d').addEventListener('command', (e) => e.preventDefault()); return go('show-modal', 'd')")), r#""d,show-modal,a,true,false,true,true,false,false,false""#);
}

#[test]
fn the_top_layer_paints_over_the_document() {
    // The container clips its content and has an opacity and a transform; another box has the largest `z-index`.
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<style>[popover]{{margin:0;border:0;padding:0;left:0;top:0;width:100px;height:100px}}</style>
         <div style='overflow:hidden;width:10px;height:10px;opacity:0.5;transform:translate(50px,50px)'><div id=p popover=manual style='background:#010203'>p<div id=in style='position:absolute;z-index:-1;width:20px;height:20px'></div></div></div>
         <div id=z style='position:absolute;z-index:2147483647;left:0;top:0;width:60px;height:60px;background:#040506'></div>
         <div id=q popover=manual style='background:#070809;width:50px;height:50px;z-index:-5'></div>"
    ));
    eval(&mut h, "document.getElementById('q').showPopover(); document.getElementById('p').showPopover()");
    h.settle();
    let r = h.rect("p");
    assert_eq!((r.x, r.y, r.width), (0.0, 0.0, 100.0));
    assert_eq!(h.page.hit_test(5.0, 80.0), Some(h.id("p")));
    assert_ne!(h.page.hit_test(5.0, 5.0), Some(h.id("q")));
    assert_ne!(h.page.hit_test(5.0, 5.0), Some(h.id("z")));
    // The popover that came last is on the top.
    eval(&mut h, "document.getElementById('q').hidePopover(); document.getElementById('q').showPopover()");
    h.settle();
    assert_eq!(h.page.hit_test(5.0, 5.0), Some(h.id("q")));
    assert_eq!(h.page.hit_test(55.0, 55.0), h.page.hit_test(5.0, 80.0));
    h.page.check_incremental().unwrap();
}

#[test]
fn an_absolute_popover_scrolls_with_the_document() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<div style='height:2000px'></div><span id=p popover style='position:absolute;inset:auto;left:10px;top:400px;margin:0'>p</span><div id=s popover=manual style='position:static;inset:auto;margin:0'>s</div>"));
    eval(&mut h, "document.getElementById('p').showPopover(); document.getElementById('s').showPopover(); scrollTo(0, 300)");
    h.settle();
    assert_eq!(eval(&mut h, "const r = document.getElementById('p').getBoundingClientRect(); return [r.x, r.y, getComputedStyle(document.getElementById('p')).display, getComputedStyle(document.getElementById('s')).position]"), r#"[10,100,"block","absolute"]"#);
    h.page.check_incremental().unwrap();
}

#[test]
fn the_tab_key_goes_into_the_popover_of_the_button() {
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<div id=p popover><input id=i1><input id=i2></div><button id=b popovertarget=p>b</button><input id=after>"
    ));
    h.click_id("b");
    assert_eq!(h.page.focused(), Some(h.id("b")));
    for id in ["i1", "i2", "after"] {
        h.key("Tab");
        assert_eq!(h.page.focused(), Some(h.id(id)), "{id}");
    }
    // Shift and Tab go back the same way.
    for id in ["i2", "i1", "b"] {
        h.page.focus_next(true);
        assert_eq!(h.page.focused(), Some(h.id(id)), "back to {id}");
    }
}

#[test]
fn the_focus_of_a_popover() {
    let mut h = harness(&format!(
        "<!doctype html>{PLAIN}<input id=first><div id=p popover><input id=i1><input id=i2 autofocus></div><div id=q popover><input id=j></div>"
    ));
    let active = "document.activeElement.id";
    assert_eq!(eval(&mut h, &format!("document.getElementById('first').focus(); document.getElementById('q').showPopover(); const a = {active}; document.getElementById('p').showPopover(); return [a, {active}]")), r#"["first","i2"]"#);
    assert_eq!(eval(&mut h, &format!("document.getElementById('p').hidePopover(); return {active}")), "\"first\"");
    // The focus is not in the popover: it stays.
    assert_eq!(eval(&mut h, &format!("document.getElementById('p').showPopover(); document.getElementById('first').blur(); document.getElementById('i2').blur(); document.getElementById('p').hidePopover(); return document.activeElement.tagName")), "\"BODY\"");
}

#[test]
fn a_close_watcher() {
    let mut h = harness("<!doctype html><button id=b>b</button>");
    let make = "globalThis.log = []; globalThis.make = (stop, options) => { const w = new CloseWatcher(options); w.oncancel = (e) => { log.push('cancel' + e.cancelable); if (stop) e.preventDefault(); }; w.onclose = () => log.push('close'); return w; };";
    assert_eq!(eval(&mut h, &format!("{make} const w = make(false); w.requestClose(); w.requestClose(); return log")), r#"["canceltrue","close"]"#);
    assert_eq!(eval(&mut h, "log.length = 0; const w = make(true); w.requestClose(); const a = log.join(); w.close(); w.close(); return [a, log.join()]"), r#"["canceltrue","canceltrue,close"]"#);
    // Without an action of the user, the Escape key closes the watcher, and nothing can stop it.
    eval(&mut h, "log.length = 0; make(true)");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return log"), r#"["cancelfalse","close"]"#);
    // After an action of the user, a listener can keep it open one time.
    h.click_id("b");
    eval(&mut h, "log.length = 0; make(true)");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return log"), r#"["canceltrue"]"#);
    h.key("Escape");
    assert_eq!(eval(&mut h, "return log"), r#"["canceltrue","cancelfalse","close"]"#);
    assert_eq!(eval(&mut h, "log.length = 0; const c = new AbortController(); const w = make(false, { signal: c.signal }); c.abort(); w.close(); w.destroy(); return log"), "[]");
    // The Escape key stays a key of the page when nothing can close.
    h.key("Escape");
    assert_eq!(eval(&mut h, "return log"), "[]");
}

/// Anchor positioning is not implemented. A page that asks must get the answer "false": then it uses its script.
#[test]
fn anchor_positioning_is_not_supported() {
    let mut h = harness("<!doctype html><style>p{top:1px} @supports (anchor-name: --a) { p{top:2px} }</style><p id=p popover>x</p>");
    assert_eq!(
        eval(&mut h, "return [['anchor-name', '--a'], ['position-anchor', '--a'], ['position-area', 'bottom'], ['position-try-fallbacks', 'flip-block'], ['position-try', 'flip-block'], ['top', 'anchor(bottom)'], ['top', 'calc(anchor(bottom) + 1px)'], ['width', 'anchor-size(width)']].some(([p, v]) => CSS.supports(p, v)) + getComputedStyle(document.getElementById('p')).top"),
        "\"false1px\""
    );
}
