//! The `dialog` element (HTML Standard, section 4.11.4), inert content, and the pseudo-classes of the top layer.
//! The expected logs of the events are the logs of Chrome 159.

mod common;

use common::{harness, Harness, PLAIN};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn tasks(h: &mut Harness) {
    h.clock.advance(1.0);
    h.settle();
}

const START: &str = "<script>
const $ = (s) => document.getElementById(s); let log = []; const name = (n) => n && (n.id || n.tagName);
for (const t of ['cancel', 'close', 'beforetoggle', 'toggle', 'focusin', 'click', 'submit']) document.addEventListener(t, (e) =>
  log.push(t + '@' + name(e.target) + (e.newState ? ':' + e.oldState + '>' + e.newState : t === 'cancel' ? ':' + e.cancelable : '')), true);
const take = () => { const l = log; log = []; return l.join(' '); };
const active = () => name(document.activeElement);
const state = (d) => [d.open, d.matches(':modal'), d.matches(':open'), d.closedBy, d.returnValue].join();
</script>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{START}{body}"))
}

#[test]
fn a_modal_dialog_makes_the_document_inert() {
    let mut h = page("<button id=b>b</button><a id=a href=/x>a</a><dialog id=d style='width:100px;height:50px'><input id=i><button id=c>c</button></dialog>");
    eval(&mut h, "$('b').focus(); $('d').showModal(); take()");
    h.settle();
    assert_eq!(eval(&mut h, "return [state($('d')), active()]"), r#"["true,true,true,closerequest,","i"]"#);
    let r = h.rect("d");
    // 100 + 2 * 20 of padding + 2 * 3 of border, in the center of 400 x 300.
    assert_eq!((r.x, r.y, r.width, r.height), (127.0, 102.0, 146.0, 96.0));
    // The backdrop gets the hit test as the dialog.
    assert_eq!(h.page.hit_test(5.0, 5.0), Some(h.id("d")));
    assert_eq!(eval(&mut h, "return [name(document.elementFromPoint(5, 5)), getComputedStyle($('d'), '::backdrop').backgroundColor]"), r#"["d","rgba(0, 0, 0, 0.102)"]"#);
    // An element outside of the dialog gets no focus and no click.
    assert_eq!(eval(&mut h, "$('b').focus(); return active()"), "\"i\"");
    for id in ["c", "i"] {
        h.key("Tab");
        assert_eq!(h.page.focused(), Some(h.id(id)));
    }
    h.page.check_incremental().unwrap();
    eval(&mut h, "take(); $('d').close('done')");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return [take(), active(), state($('d'))]"), r#"["beforetoggle@d:open>closed focusin@b close@d toggle@d:open>closed","b","false,false,false,none,done"]"#);
    assert_eq!(h.page.hit_test(5.0, 5.0), Some(h.id("b")));
    h.page.check_incremental().unwrap();
}

#[test]
fn the_escape_key_asks_the_dialog() {
    let mut h = page("<button id=b>b</button><dialog id=d><button id=c>c</button></dialog>");
    eval(&mut h, "$('d').showModal()");
    tasks(&mut h);
    eval(&mut h, "take()");
    // There was no action of the user: the event cannot be canceled.
    h.key("Escape");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return take()"), r#""cancel@d:false beforetoggle@d:open>closed close@d toggle@d:open>closed""#);
    h.click_id("b");
    eval(&mut h, "$('d').showModal(); $('d').oncancel = (e) => e.preventDefault()");
    tasks(&mut h);
    eval(&mut h, "take()");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return [take(), $('d').open]"), r#"["cancel@d:true",true]"#);
    // The second press of the key closes it.
    h.key("Escape");
    assert_eq!(eval(&mut h, "return $('d').open"), "false");
    // `closedby=none` refuses the key, and `requestClose` still works.
    eval(&mut h, "$('d').closedBy = 'none'; $('d').oncancel = null; $('d').showModal(); take()");
    h.key("Escape");
    assert_eq!(eval(&mut h, "const a = [$('d').open, take()]; $('d').requestClose('r'); return [a[0], $('d').open, $('d').returnValue]"), r#"[true,false,"r"]"#);
    // A canceled `keydown` event keeps the dialog open.
    eval(&mut h, "$('d').closedBy = 'any'; $('d').showModal(); addEventListener('keydown', (e) => e.preventDefault())");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return $('d').open"), "true");
}

#[test]
fn a_press_outside_closes_a_dialog_with_closedby_any() {
    let mut h = page("<button id=b>b</button><dialog id=d closedby=any style='width:100px;height:50px'><button id=c>c</button></dialog>");
    eval(&mut h, "$('d').showModal()");
    tasks(&mut h);
    eval(&mut h, "take()");
    // In the dialog, and on its padding.
    h.click_id("c");
    h.click(140.0, 110.0);
    assert_eq!(eval(&mut h, "return $('d').open"), "true");
    // A press that starts in the dialog and ends outside.
    h.down(140.0, 110.0);
    h.up(5.0, 5.0);
    assert_eq!(eval(&mut h, "return $('d').open"), "true");
    eval(&mut h, "take()");
    h.click(5.0, 5.0);
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return take().replace(/focusin@[a-zA-Z]+ /g, '')"), r#""cancel@d:true beforetoggle@d:open>closed close@d toggle@d:open>closed""#);
    // Without the attribute, a press outside keeps the dialog.
    eval(&mut h, "$('d').removeAttribute('closedby'); $('d').showModal()");
    h.click(5.0, 5.0);
    assert_eq!(eval(&mut h, "return $('d').open"), "true");
    // A dialog that is not modal, and that opened with its attribute.
    eval(&mut h, "$('d').close(); $('d').setAttribute('closedby', 'any'); $('d').setAttribute('open', '')");
    h.settle();
    h.click(5.0, 250.0);
    assert_eq!(eval(&mut h, "return $('d').open"), "false");
}

#[test]
fn a_dialog_that_is_not_modal() {
    let mut h = page("<button id=b>b</button><dialog id=d>text</dialog><dialog id=e open>e</dialog>");
    assert_eq!(eval(&mut h, "$('b').focus(); $('d').show(); return [state($('d')), state($('e')), active()]"), r#"["true,false,true,none,","true,false,true,none,","d"]"#);
    h.settle();
    assert_eq!(eval(&mut h, "const s = getComputedStyle($('d')); return [s.position, s.display, s.borderTopWidth, s.paddingTop]"), r#"["absolute","block","3px","20px"]"#);
    // The document is not inert.
    h.click_id("b");
    assert_eq!(eval(&mut h, "return active()"), "\"b\"");
    assert_eq!(
        eval(&mut h, "const r = []; const t = (f) => { try { r.push(String(f())); } catch (e) { r.push(e.name); } }; t(() => $('d').show()); t(() => $('d').showModal()); $('d').close(); t(() => $('d').requestClose());
            const n = document.createElement('dialog'); t(() => n.showModal()); t(() => { n.show(); return n.open; }); t(() => { $('d').closedBy = 'zz'; return $('d').closedBy; });
            t(() => { $('d').popover = 'manual'; $('d').showPopover(); return $('d').matches(':popover-open') + getComputedStyle($('d')).display; }); t(() => $('d').showModal()); t(() => HTMLDialogElement.prototype.close.call(document.body));
            t(() => Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, 'returnValue').get.call(document.body)); return r"),
        r#"["undefined","InvalidStateError","undefined","InvalidStateError","true","none","trueblock","InvalidStateError","TypeError","TypeError"]"#
    );
}

#[test]
fn the_focus_rules_of_a_dialog() {
    let mut h = page("<button id=b>b</button><dialog id=d><p id=p tabindex=-1>x</p><input id=i><div><input id=j autofocus></div></dialog><dialog id=e autofocus><input id=k></dialog><dialog id=f><input disabled><span tabindex=0 hidden></span></dialog>");
    assert_eq!(eval(&mut h, "$('d').showModal(); const a = active(); $('d').close(); $('j').autofocus = false; $('d').showModal(); const b = active(); $('d').close(); $('e').showModal(); const c = active(); $('e').close(); $('f').showModal(); const r = [a, b, c, active()]; $('f').close(); return r"),
        r#"["j","p","e","f"]"#);
    // The dialogs nest: the last one has the focus, and it gives it back.
    assert_eq!(eval(&mut h, "$('b').focus(); $('d').showModal(); $('e').showModal(); $('i').focus(); const a = active(); $('e').close(); const b = active(); $('d').close(); return [a, b, active()]"), r#"["e","p","b"]"#);
}

#[test]
fn a_form_with_the_method_dialog() {
    let mut h = page("<dialog id=d><form id=f method=dialog><input id=i required value=x><button id=s value=yes>s</button><button id=n>n</button></form></dialog><dialog id=o><form id=g method=post action=/x><button id=t formmethod=dialog value=t>t</button></form></dialog>");
    eval(&mut h, "$('d').showModal()");
    tasks(&mut h);
    eval(&mut h, "take()");
    h.click_id("s");
    tasks(&mut h);
    assert_eq!(eval(&mut h, "return [take().replace(/focusin@[a-zA-Z]+ /g, ''), state($('d')), location.href]"),
        r#"["click@s submit@f beforetoggle@d:open>closed toggle@d:closed>closed close@d","false,false,false,none,yes","http://portal.test/"]"#.replace("toggle@d:closed>closed close@d", "close@d toggle@d:open>closed"));
    // A button without a value keeps the return value. The dialog stays open if the form is not valid.
    eval(&mut h, "$('d').showModal(); $('n').click()");
    h.settle();
    assert_eq!(eval(&mut h, "const a = state($('d')); $('i').value = ''; $('d').showModal(); $('n').click(); return [a, $('d').open]"), r#"["false,false,false,none,yes",true]"#);
    h.settle();
    assert_eq!(eval(&mut h, "const a = $('d').open; $('d').close(); $('o').showModal(); $('t').click(); return a"), "true");
    h.settle();
    assert_eq!(eval(&mut h, "return [$('o').open, $('o').returnValue]"), r#"[false,"t"]"#);
    assert_eq!(h.net.requests().len(), 0, "a form with the method dialog sends nothing");
}

#[test]
fn inert_content() {
    let mut h = page("<div id=w inert><button id=a>a</button><input id=i><p id=p>text</p></div><button id=b>b</button><label id=l for=i>l</label>");
    assert_eq!(eval(&mut h, "$('a').focus(); $('i').focus(); return [active(), $('w').inert, $('a').inert, $('a').matches(':disabled')]"), r#"["BODY",true,false,false]"#);
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(h.id("b")));
    let r = h.rect("a");
    let hit = h.page.hit_test(r.x + 2.0, r.y + 2.0);
    assert!(hit != Some(h.id("a")) && hit != Some(h.id("w")), "{hit:?}");
    eval(&mut h, "take(); $('b').blur()");
    h.click_id("a");
    h.click_id("i");
    assert_eq!(h.page.focused(), None);
    // A script can dispatch a click at inert content.
    assert_eq!(eval(&mut h, "take(); $('a').click(); return take()"), "\"click@a\"");
    // An element that becomes inert loses the focus.
    eval(&mut h, "$('w').inert = false; $('i').focus()");
    h.settle();
    assert_eq!(eval(&mut h, "return active()"), "\"i\"");
    eval(&mut h, "$('w').setAttribute('inert', '')");
    h.settle();
    assert_eq!(eval(&mut h, "return active()"), "\"BODY\"");
    // An element that loses its box loses the focus too.
    eval(&mut h, "$('w').inert = false; $('b').focus()");
    h.settle();
    eval(&mut h, "$('b').style.display = 'none'");
    h.settle();
    assert_eq!(eval(&mut h, "return active()"), "\"BODY\"");
    // A modal dialog in inert content is not inert by itself, but the attribute on the dialog counts.
    let mut h = page("<div inert><dialog id=d><button id=c>c</button></dialog></div>");
    eval(&mut h, "$('d').showModal()");
    h.settle();
    assert_eq!(eval(&mut h, "return active()"), "\"c\"");
    h.page.check_incremental().unwrap();
}

#[test]
fn the_pseudo_classes() {
    let mut h = page("<details id=t open></details><details id=u></details><select id=s><option>1<option>2</select><input id=i><div id=x lang=zh-Hant-TW><p id=p></p><p id=q lang=''></p></div><p id=en lang=en-GB></p>
        <style>:is(:fullscreen, :autofill, :-webkit-autofill, p) { color: rgb(1, 2, 3) } p:lang(zh) { color: rgb(4, 5, 6) } details:open { color: rgb(7, 8, 9) }</style>");
    assert_eq!(
        eval(&mut h, "const m = (id, s) => $(id).matches(s); const c = (id) => getComputedStyle($(id)).color;
            return [m('t', ':open'), m('u', ':open'), m('s', ':open'), m('i', ':autofill'), m('i', ':fullscreen'), m('p', ':lang(zh)'), m('p', ':lang(\"*-TW\")'), m('q', ':lang(zh)'), m('en', ':lang(zh, en)'), m('en', ':lang(en-US)'), c('p'), c('q'), c('t'), c('u')]"),
        r#"[true,false,false,false,false,true,true,false,true,false,"rgb(4, 5, 6)","rgb(1, 2, 3)","rgb(7, 8, 9)","rgb(0, 0, 0)"]"#
    );
    // A change of `lang` and of `open` reaches the descendants.
    eval(&mut h, "$('x').lang = 'fr'; $('u').open = true");
    h.settle();
    assert_eq!(eval(&mut h, "return [getComputedStyle($('p')).color, getComputedStyle($('u')).color]"), r#"["rgb(1, 2, 3)","rgb(7, 8, 9)"]"#);
    h.page.check_incremental().unwrap();
    h.click_id("s");
    assert_eq!(eval(&mut h, "return $('s').matches(':open')"), "true");
    h.key("Escape");
    assert_eq!(eval(&mut h, "return $('s').matches(':open')"), "false");
    assert_eq!(eval(&mut h, "return ['selector(:modal)', 'selector(:popover-open)', 'selector(::backdrop)', 'selector(:open)', 'selector(:lang(en))', 'selector(:autofill)'].map((s) => CSS.supports(s))"), "[true,true,true,true,true,true]");
}
