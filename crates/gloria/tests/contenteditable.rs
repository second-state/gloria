//! The editing of an editing host (`contenteditable`, `designMode`): the keys, the text, the input events, the
//! history, the editing commands, and the paste.
//!
//! A character is 10px wide and a line is 20px high (`common`).

mod common;

use common::{harness, Harness, PLAIN};
use gloria::host::Clipboard;
use gloria::page::InputEvent;
use std::cell::RefCell;
use std::rc::Rc;

/// The events of the editing host go into `log`.
const LOG: &str = "<script>var log = [];
    const show = (e) => { const r = e.getTargetRanges()[0]; const name = (n) => n.nodeType === 3 ? JSON.stringify(n.data) : n.nodeName.toLowerCase();
        return `${e.type} ${e.inputType} ${JSON.stringify(e.data)} ${e.cancelable}${r ? ` ${name(r.startContainer)} ${r.startOffset} ${name(r.endContainer)} ${r.endOffset}` : ''}`; };
    for (const type of ['beforeinput', 'input']) document.addEventListener(type, (e) => log.push(show(e)));</script>";

fn page(body: &str) -> Harness {
    // The elements with an id are variables of the scripts of the tests.
    harness(&format!("{PLAIN}<style>p{{margin:0}}</style>{body}<script>for (const e of document.querySelectorAll('[id]')) window[e.id] = e;</script>"))
}

fn eval(h: &mut Harness, script: &str) -> String {
    h.page.eval(script).unwrap()
}

/// The content of the element `e` with the selection: `|` is a collapsed selection, `[` and `]` are the ends.
fn content(h: &mut Harness) -> String {
    eval(
        h,
        "(() => { const s = getSelection(); const out = (n) => {
            let t = '';
            const mark = (i) => { if (s.rangeCount) { const r = s.getRangeAt(0);
                const a = r.startContainer === n && r.startOffset === i, b = r.endContainer === n && r.endOffset === i;
                if (a && b) t += '|'; else if (a) t += '['; else if (b) t += ']'; } };
            if (n.nodeType === 3) { for (let i = 0; i <= n.data.length; i++) { mark(i); t += n.data[i] === '\\u00a0' ? '_' : n.data[i] ?? ''; } return t; }
            const kids = [...n.childNodes];
            kids.forEach((c, i) => { mark(i); t += c.nodeType === 1 ? (c.childNodes.length || !['BR', 'IMG'].includes(c.nodeName) ? `<${c.nodeName.toLowerCase()}>${out(c)}</${c.nodeName.toLowerCase()}>` : `<${c.nodeName.toLowerCase()}>`) : out(c); });
            mark(kids.length);
            return t; };
          return out(e); })()",
    )
}

/// Puts the caret at a place of a text node: `path` is an expression for the node.
fn caret(h: &mut Harness, path: &str, offset: usize) {
    eval(h, &format!("e.focus(); getSelection().collapse({path}, {offset}); 0"));
    h.settle();
}

fn select(h: &mut Harness, start: (&str, usize), end: (&str, usize)) {
    eval(h, &format!("e.focus(); getSelection().setBaseAndExtent({}, {}, {}, {}); 0", start.0, start.1, end.0, end.1));
    h.settle();
}

#[test]
fn the_attribute_makes_an_editing_host() {
    let mut h = page(
        "<div id=e contenteditable>ab<span id=s>cd</span><span id=n contenteditable=false>no<b id=y contenteditable=true>yes</b></span></div>
        <div id=p contenteditable=plaintext-only>x</div><div id=o>out</div><div id=bad contenteditable=maybe>x</div>",
    );
    assert_eq!(eval(&mut h, "[e, s, n, y, p, o, bad].map((x) => x.isContentEditable).join()"), "true,true,false,true,true,false,false");
    assert_eq!(eval(&mut h, "[e, s, n, y, p, o, bad].map((x) => x.contentEditable).join()"), "true,inherit,false,true,plaintext-only,inherit,inherit");
    // An editing host can have the focus, and the Tab key visits it.
    assert_eq!(eval(&mut h, "[e.tabIndex, s.tabIndex, y.tabIndex, o.tabIndex].join()"), "0,-1,0,-1");
    assert_eq!(eval(&mut h, "e.focus(); document.activeElement.id"), "e");
    h.key("Tab");
    assert_eq!(eval(&mut h, "document.activeElement.id"), "y");
    // The property sets the attribute.
    assert_eq!(eval(&mut h, "o.contentEditable = 'TRUE'; [o.getAttribute('contenteditable'), o.isContentEditable]"), "true,true");
    assert_eq!(eval(&mut h, "o.contentEditable = 'inherit'; [o.hasAttribute('contenteditable'), o.isContentEditable]"), "false,false");
    assert_eq!(eval(&mut h, "try { o.contentEditable = 'x' } catch (err) { err.name }"), "SyntaxError");
    // `designMode` makes each node of the document editable.
    assert_eq!(eval(&mut h, "[document.designMode, document.designMode = 'ON', document.designMode, o.isContentEditable, n.isContentEditable]"), "off,ON,on,true,false");
    assert_eq!(eval(&mut h, "document.designMode = 'off'; [document.designMode, o.isContentEditable]"), "off,false");
}

#[test]
fn the_user_types_and_deletes_text() {
    let mut h = page(&format!("<div id=e contenteditable style='width:300px'>Hello world</div>{LOG}"));
    h.clock.advance(1000.0);
    h.click(51.0, 10.0);
    assert_eq!(eval(&mut h, "document.activeElement.id"), "e");
    assert_eq!(content(&mut h), "Hello| world");
    // The host learns that it must show its keyboard.
    h.settle();
    let state = h.page.text_input_state().expect("an editing host with the focus has a text input state");
    assert_eq!((state.node, state.value.as_str(), state.selection), (h.id("e"), "Hello world", (5, 5)));
    assert_eq!((state.caret.x, state.caret.y, state.caret.height), (50.0, 0.0, 20.0));
    h.text(",");
    assert_eq!(content(&mut h), "Hello,| world");
    assert_eq!(eval(&mut h, "log.splice(0).join(';')"), r#"beforeinput insertText "," true "Hello world" 5 "Hello world" 5;input insertText "," false"#);
    h.key("Backspace");
    assert_eq!(content(&mut h), "Hello| world");
    assert_eq!(eval(&mut h, "log.splice(0).join(';')"), r#"beforeinput deleteContentBackward null true "Hello, world" 5 "Hello, world" 6;input deleteContentBackward null false"#);
    h.key("Delete");
    assert_eq!(content(&mut h), "Hello|world");
    h.key("Ctrl+Backspace");
    assert_eq!(content(&mut h), "|world");
    assert!(eval(&mut h, "log.splice(0).join(';')").contains("beforeinput deleteWordBackward null true"));
    h.key("Ctrl+Delete");
    assert_eq!(content(&mut h), "|<br>");
    assert!(eval(&mut h, "log.splice(0).join(';')").contains("input deleteWordForward"));
    // Nothing is before the caret: the key changes nothing, and no `input` event comes.
    h.key("Backspace");
    assert_eq!(content(&mut h), "|<br>");
    assert_eq!(eval(&mut h, "log.splice(0).filter((l) => l.startsWith('input')).length"), "0");
    // Text replaces the selection.
    h.text("one two");
    assert_eq!(content(&mut h), "one two|");
    h.key("Shift+Ctrl+Left");
    h.text("2");
    assert_eq!(content(&mut h), "one 2|");
    // A space at the end of a line would not show: it is a no-break space until a letter comes.
    h.text(" ");
    assert_eq!(content(&mut h), "one 2_|");
    h.text("x");
    assert_eq!(content(&mut h), "one 2 x|");
    h.text(" ");
    h.text(" ");
    assert_eq!(content(&mut h), "one 2 x _|");
    assert_eq!(eval(&mut h, "e.childNodes.length"), "1");
}

#[test]
fn a_listener_cancels_an_edit() {
    let mut h = page("<div id=e contenteditable>abc</div><script>var on = true; document.addEventListener('beforeinput', (ev) => { if (on) ev.preventDefault(); });</script>");
    caret(&mut h, "e.firstChild", 1);
    h.text("x");
    h.key("Backspace");
    h.key("Enter");
    assert_eq!(content(&mut h), "a|bc");
    // A listener that removes the editing host does no damage.
    eval(&mut h, "on = false; document.addEventListener('beforeinput', () => e.remove()); 0");
    h.text("x");
    assert_eq!(eval(&mut h, "e.textContent + document.body.contains(e)"), "abcfalse");
    h.text("y");
    h.key("Backspace");
}

#[test]
fn the_listeners_of_an_edit_change_the_document() {
    // A `beforeinput` listener moves the selection out of the editing host: the edit does not change the
    // content at the new place.
    let mut h = page("<div id=e contenteditable>abc</div><p id=o>out</p><script>var mode = 'move'; var depth = 0;
        document.addEventListener('beforeinput', () => { if (mode === 'move') getSelection().collapse(document.getElementById('o').firstChild, 1); if (mode === 'swap') document.getElementById('e').innerHTML = '<i>new</i>'; });
        document.addEventListener('input', () => { if (mode === 'again') { depth++; document.execCommand('insertText', false, 'y'); } });</script>");
    caret(&mut h, "e.firstChild", 1);
    h.text("x");
    h.key("Backspace");
    h.key("Enter");
    assert_eq!(eval(&mut h, "e.innerHTML + o.innerHTML"), "abcout");
    // The listener replaces the content: the selection is at the start of the host, and the text goes there.
    eval(&mut h, "mode = 'swap'; 0");
    caret(&mut h, "e.firstChild", 1);
    h.text("x");
    assert_eq!(eval(&mut h, "e.innerHTML"), "x<i>new</i>");
    // An `input` listener edits again and again. The engine stops the calls, and the page stays in order.
    eval(&mut h, "mode = 'again'; 0");
    h.text("z");
    let depth: usize = eval(&mut h, "mode = ''; depth").parse().unwrap();
    assert!(depth > 10 && depth < 100_000, "{depth}");
    h.text("!");
    assert!(eval(&mut h, "e.textContent").contains('!'));
    h.page.check_incremental().unwrap();
    while h.page.undo() {}
}

#[test]
fn the_enter_key_makes_a_paragraph_and_a_line_break() {
    let mut h = page(&format!("<div id=e contenteditable><p>Hello world</p></div>{LOG}"));
    caret(&mut h, "e.firstChild.firstChild", 5);
    h.key("Enter");
    assert_eq!(content(&mut h), "<p>Hello</p><p>| world</p>");
    assert_eq!(eval(&mut h, "log.splice(0).map((l) => l.split(' ').slice(0, 2).join(' ')).join(';')"), "beforeinput insertParagraph;input insertParagraph");
    // At the end of a block the new block has a `br` element, so that it has a line.
    h.key("End");
    h.key("Enter");
    assert_eq!(content(&mut h), "<p>Hello</p><p> world</p><p>|<br></p>");
    h.text("x");
    assert_eq!(content(&mut h), "<p>Hello</p><p> world</p><p>x|</p>");
    // Shift+Enter makes a line break. At the end of a block a second `br` element gives the new line its height.
    h.key("Shift+Enter");
    assert_eq!(content(&mut h), "<p>Hello</p><p> world</p><p>x<br>|<br></p>");
    assert!(eval(&mut h, "log.splice(0).join(';')").contains("input insertLineBreak"));
    h.text("y");
    assert_eq!(content(&mut h), "<p>Hello</p><p> world</p><p>x<br>y|</p>");
    // Backspace at the start of a block joins it to the block before it.
    caret(&mut h, "e.children[1].firstChild", 0);
    h.key("Backspace");
    assert_eq!(content(&mut h), "<p>Hello| world</p><p>x<br>y</p>");
    // Delete at the end of a block joins the next block to it.
    h.key("End");
    h.key("Delete");
    assert_eq!(content(&mut h), "<p>Hello world|x<br>y</p>");
    // Text directly in the editing host: the rest of the line goes into a `div` element.
    eval(&mut h, "e.innerHTML = 'abcd'; 0");
    caret(&mut h, "e.firstChild", 2);
    h.key("Enter");
    assert_eq!(content(&mut h), "ab<div>|cd</div>");
    // A selection over two blocks goes away, and the blocks join.
    eval(&mut h, "e.innerHTML = '<p>one</p><p>two</p><p>three</p>'; 0");
    select(&mut h, ("e.children[0].firstChild", 1), ("e.children[2].firstChild", 2));
    h.key("Backspace");
    assert_eq!(content(&mut h), "<p>o|ree</p>");
}

#[test]
fn a_host_for_plain_text_takes_no_elements() {
    let mut h = page("<div id=e contenteditable=plaintext-only>ab</div>");
    caret(&mut h, "e.firstChild", 1);
    h.key("Enter");
    assert_eq!(content(&mut h), "a<br>|b");
    h.key("Ctrl+b");
    h.text("x");
    assert_eq!(content(&mut h), "a<br>x|b");
    let board = Board::default();
    *board.0.borrow_mut() = ("plain".to_string(), "<b>rich</b> text".to_string());
    h.page.set_clipboard(Box::new(board));
    assert!(h.page.paste());
    assert_eq!(content(&mut h), "a<br>xplain|b");
    assert_eq!(eval(&mut h, "document.execCommand('insertHTML', false, '<i>i</i>!'); e.innerHTML"), "a<br>xplaini!b");
}

#[test]
fn the_arrow_keys_move_the_caret_through_the_elements() {
    let mut h = page("<div id=e contenteditable style='width:300px'><p>ab<b>cd</b>ef</p><p>gh</p></div><p id=after>after</p>");
    caret(&mut h, "e.firstChild.firstChild", 1);
    for _ in 0..3 {
        h.key("Right");
    }
    h.text("X");
    assert_eq!(eval(&mut h, "e.firstChild.textContent"), "abcdXef");
    h.key("End");
    h.key("Right");
    h.text("Y");
    assert_eq!(eval(&mut h, "e.lastChild.textContent"), "Ygh");
    h.key("Up");
    h.text("Z");
    assert_eq!(eval(&mut h, "e.firstChild.textContent"), "aZbcdXef");
    h.key("Ctrl+End");
    h.text("!");
    assert_eq!(eval(&mut h, "e.lastChild.textContent"), "Ygh!");
    // The caret does not leave the editing host.
    h.key("Right");
    h.key("Down");
    h.text("?");
    assert_eq!(eval(&mut h, "e.lastChild.textContent + after.textContent"), "Ygh!?after");
    h.key("Ctrl+Home");
    h.key("Left");
    h.text("^");
    assert_eq!(eval(&mut h, "e.firstChild.textContent"), "^aZbcdXef");
    // The page paints the caret of the editing host, and the caret blinks.
    let caret_of = |h: &Harness| h.page.display_list().items.iter().any(|i| matches!(i, gloria::paint::DisplayItem::Rect { rect, .. } if rect.width == 1.0 && rect.height == 20.0 && rect.x == 10.0));
    h.settle();
    assert!(caret_of(&h));
    h.clock.advance(530.0);
    h.settle();
    assert!(!caret_of(&h));
}

#[test]
fn the_text_of_an_input_method() {
    let mut h = page(&format!("<div id=e contenteditable>ab</div>{LOG}"));
    caret(&mut h, "e.firstChild", 1);
    h.page.handle_event(InputEvent::Composition { text: "n".to_string(), cursor: 1 });
    assert_eq!(content(&mut h), "an|b");
    assert_eq!(eval(&mut h, "log.splice(0).join(';')"), r#"beforeinput insertCompositionText "n" false "ab" 1 "ab" 1;input insertCompositionText "n" false"#);
    h.page.handle_event(InputEvent::Composition { text: "ni".to_string(), cursor: 1 });
    assert_eq!(content(&mut h), "an|ib");
    // The text that the user accepts replaces the text of the composition.
    h.page.handle_event(InputEvent::CompositionEnd);
    assert_eq!(content(&mut h), "a|b");
    h.text("\u{4f60}");
    assert_eq!(content(&mut h), "a\u{4f60}|b");
    let log = eval(&mut h, "log.splice(0).join(';')");
    assert!(log.contains("input deleteCompositionText") && log.ends_with(r#"input insertText "你" false"#), "{log}");
    // Committed text that comes while the composition shows replaces it. A space in the text of a composition
    // stays a space, so that the page finds the text again.
    h.page.handle_event(InputEvent::Composition { text: "ha ".to_string(), cursor: 3 });
    h.page.handle_event(InputEvent::Composition { text: "ha o".to_string(), cursor: 4 });
    assert_eq!(content(&mut h), "a\u{4f60}ha o|b");
    h.text("\u{597d}");
    assert_eq!(content(&mut h), "a\u{4f60}\u{597d}|b");
}

#[test]
fn undo_and_redo_of_an_editing_host() {
    let mut h = page(&format!("<div id=e contenteditable><p>one</p></div>{LOG}"));
    caret(&mut h, "e.firstChild.firstChild", 3);
    assert!(!h.page.undo());
    for c in [" ", "t", "w", "o"] {
        h.text(c);
    }
    h.key("Enter");
    h.text("x");
    assert_eq!(content(&mut h), "<p>one two</p><p>x|</p>");
    eval(&mut h, "log.length = 0");
    // The characters that the user typed one after the other are one entry.
    assert!(h.page.undo());
    assert_eq!(content(&mut h), "<p>one two</p><p>|<br></p>");
    assert_eq!(eval(&mut h, "log.splice(0).join(';')"), "beforeinput historyUndo null true;input historyUndo null false");
    h.key("Ctrl+z");
    assert_eq!(content(&mut h), "<p>one two|</p>");
    h.key("Ctrl+z");
    assert_eq!(content(&mut h), "<p>one|</p>");
    assert!(!h.page.undo());
    assert!(h.page.redo());
    assert_eq!(content(&mut h), "<p>one two|</p>");
    h.key("Ctrl+Shift+z");
    h.key("Ctrl+y");
    assert_eq!(content(&mut h), "<p>one two</p><p>x|</p>");
    assert!(!h.page.redo());
    // A new edit removes the entries for redo.
    h.page.undo();
    h.text("y");
    assert!(!h.page.redo());
    assert_eq!(content(&mut h), "<p>one two</p><p>y|</p>");
    // A script changes the content: the history does not apply to it.
    eval(&mut h, "e.firstChild.firstChild.data = 'changed'; 0");
    assert!(!h.page.undo());
    assert_eq!(eval(&mut h, "e.textContent"), "changedy");
    // The history has a limit.
    for i in 0..150 {
        h.text("a");
        h.key(if i % 2 == 0 { "Left" } else { "Right" });
    }
    let mut steps = 0;
    while steps < 200 && h.page.undo() {
        steps += 1;
    }
    assert_eq!(steps, 100);
}

#[test]
fn the_format_keys_and_commands() {
    let mut h = page(&format!("<div id=e contenteditable>one two three</div>{LOG}"));
    select(&mut h, ("e.firstChild", 4), ("e.firstChild", 7));
    h.key("Ctrl+b");
    assert_eq!(content(&mut h), "one <b>[two]</b> three");
    assert_eq!(eval(&mut h, "log.splice(0).map((l) => l.split(' ').slice(0, 2).join(' ')).join(';')"), "beforeinput formatBold;input formatBold");
    assert_eq!(eval(&mut h, "[document.queryCommandState('bold'), document.queryCommandState('italic'), document.queryCommandValue('bold')]"), "true,false,true");
    h.key("Ctrl+i");
    assert_eq!(content(&mut h), "one <b><i>[two]</i></b> three");
    // The same key takes the format away.
    h.key("Ctrl+b");
    assert_eq!(content(&mut h), "one <i>[two]</i> three");
    assert_eq!(eval(&mut h, "document.execCommand('underline')"), "true");
    assert_eq!(content(&mut h), "one <i><u>[two]</u></i> three");
    assert_eq!(eval(&mut h, "document.execCommand('italic'); document.execCommand('underline'); e.innerHTML"), "one two three");
    // A part of an element with the format loses it: the element splits.
    eval(&mut h, "e.innerHTML = '<b>abcdef</b>'; 0");
    select(&mut h, ("e.firstChild.firstChild", 2), ("e.firstChild.firstChild", 4));
    h.key("Ctrl+b");
    assert_eq!(eval(&mut h, "e.innerHTML"), "<b>ab</b>cd<b>ef</b>");
    // A style gives the state too.
    eval(&mut h, "e.innerHTML = '<span style=\"font-weight:bold\">x</span>y'; 0");
    select(&mut h, ("e.firstChild.firstChild", 0), ("e.firstChild.firstChild", 1));
    assert_eq!(eval(&mut h, "document.queryCommandState('bold')"), "true");
    // With a collapsed selection the next text gets the format.
    eval(&mut h, "e.innerHTML = 'ab'; 0");
    caret(&mut h, "e.firstChild", 1);
    h.key("Ctrl+b");
    assert_eq!(eval(&mut h, "document.queryCommandState('bold')"), "true");
    h.text("x");
    h.text("y");
    assert_eq!(content(&mut h), "a<b>xy|</b>b");
    h.key("Ctrl+b");
    h.text("z");
    assert_eq!(content(&mut h), "a<b>xy</b>z|b");
    // Text with a space that becomes a no-break space gets the format too.
    h.key("End");
    h.key("Ctrl+i");
    h.text(" w ");
    assert_eq!(content(&mut h), "a<b>xy</b>zb<i> w_|</i>");
}

#[test]
fn the_editing_commands_of_a_script() {
    let mut h = page(&format!("<div id=e contenteditable>Hello</div><p id=o>out</p>{LOG}"));
    // Without a selection in an editing host a command does nothing.
    assert_eq!(eval(&mut h, "[document.execCommand('insertText', false, 'x'), document.queryCommandEnabled('insertText'), e.textContent]"), "false,false,Hello");
    caret(&mut h, "e.firstChild", 5);
    assert_eq!(eval(&mut h, "[document.queryCommandEnabled('insertText'), document.execCommand('insertText', false, ' big'), e.textContent]"), "true,true,Hello big");
    // A command gives an `input` event and no `beforeinput` event.
    assert_eq!(eval(&mut h, "log.splice(0).join(';')"), r#"input insertText " big" false"#);
    assert_eq!(eval(&mut h, "document.execCommand('insertHTML', false, ' <i>w</i><script>window.ran = 1</scr' + 'ipt><img src=x onerror=\"window.ran = 2\">'); e.innerHTML + ' ' + typeof ran"), r#"Hello big <i>w</i><script>window.ran = 1</script><img src="x" onerror="window.ran = 2"> undefined"#);
    eval(&mut h, "e.innerHTML = 'Hello'; getSelection().collapse(e.firstChild, 5); 0");
    assert_eq!(eval(&mut h, "document.execCommand('delete'); document.execCommand('DELETE'); e.textContent"), "Hel");
    assert_eq!(eval(&mut h, "getSelection().collapse(e.firstChild, 0); document.execCommand('forwardDelete'); e.textContent"), "el");
    assert_eq!(eval(&mut h, "getSelection().collapse(e.firstChild, 1); document.execCommand('insertParagraph'); e.innerHTML"), "e<div>l</div>");
    assert_eq!(eval(&mut h, "document.execCommand('insertLineBreak'); e.innerHTML"), "e<div><br>l</div>");
    assert_eq!(eval(&mut h, "document.execCommand('undo'); e.innerHTML"), "e<div>l</div>");
    assert_eq!(eval(&mut h, "document.execCommand('redo'); e.innerHTML"), "e<div><br>l</div>");
    assert_eq!(eval(&mut h, "document.execCommand('selectAll'); getSelection().toString().length > 0 && getSelection().anchorNode === e"), "true");
    // The clipboard commands are for the user only. A command that is not implemented gives false.
    let names = "['copy', 'cut', 'paste', 'insertFromPaste', 'contentReadOnly', 'nothing']";
    assert_eq!(eval(&mut h, &format!("{names}.map((c) => document.execCommand(c, false, 'x') || document.queryCommandSupported(c) || document.queryCommandEnabled(c) || document.queryCommandState(c)).includes(true)")), "false");
    assert_eq!(eval(&mut h, "['insertText', 'insertHTML', 'delete', 'forwardDelete', 'selectAll', 'bold', 'italic', 'underline', 'insertParagraph', 'insertLineBreak', 'undo', 'redo'].every((c) => document.queryCommandSupported(c))"), "true");
    assert_eq!(eval(&mut h, "[document.queryCommandValue('insertText'), document.queryCommandIndeterm('bold')]"), ",false");
    // A document that the page does not show has no selection: its commands give false.
    assert_eq!(eval(&mut h, "const d = new DOMParser().parseFromString('<p contenteditable>x</p>', 'text/html'); [d.execCommand('insertText', false, 'y'), d.queryCommandEnabled('bold'), d.body.textContent]"), "false,false,x");
    // In design mode the commands work in the body.
    assert_eq!(eval(&mut h, "document.designMode = 'on'; getSelection().collapse(o.firstChild, 3); [document.execCommand('insertText', false, '!'), o.textContent]"), "true,out!");
}

#[test]
fn the_user_types_in_design_mode() {
    let mut h = page("<p id=o>out</p>");
    eval(&mut h, "document.designMode = 'on'; 0");
    h.clock.advance(1000.0);
    h.click(21.0, 10.0);
    h.text("X");
    assert_eq!(eval(&mut h, "o.textContent"), "ouXt");
    eval(&mut h, "document.designMode = 'off'; 0");
    h.text("Y");
    assert_eq!(eval(&mut h, "o.textContent"), "ouXt");
}

#[test]
fn a_frame_in_design_mode_is_an_editor() {
    // The usual editor of old pages: a frame of the same origin in design mode, and commands from the page.
    let mut h = page("<iframe id=f srcdoc='<body style=\"margin:0;font:20px/20px monospace\">text</body>' style='border:0;width:200px;height:60px;display:block'></iframe><p id=o>out</p>");
    h.settle();
    assert_eq!(eval(&mut h, "var d = f.contentDocument; d.designMode = 'on'; d.getSelection().collapse(d.body.firstChild, 2); d.execCommand('insertText', false, 'X') + ' ' + d.body.textContent + ' ' + d.queryCommandEnabled('bold') + ' ' + document.queryCommandEnabled('bold')"), "true teXxt true false");
    assert_eq!(eval(&mut h, "d.execCommand('delete'); d.getSelection().setBaseAndExtent(d.body.firstChild, 0, d.body.firstChild, 2); d.execCommand('bold'); d.body.innerHTML + ' ' + d.queryCommandState('bold')"), "<b>te</b>xt true");
    // The user types in the frame. The document of the page does not change, and it gets no input event.
    eval(&mut h, "var got = 0; document.addEventListener('input', () => got++); f.contentDocument.body.innerHTML = 'text'; 0");
    h.settle();
    h.clock.advance(1000.0);
    h.click(21.0, 10.0);
    h.text("Z");
    h.key("Enter");
    assert_eq!(eval(&mut h, "f.contentDocument.body.innerHTML + ' ' + o.textContent + ' ' + got"), "teZ<div>xt</div> out 0");
    // The host gets the state of the editing host in the frame for its keyboard.
    h.settle();
    let state = h.page.text_input_state().expect("the body of the frame is an editing host with the focus");
    assert_eq!((state.value.as_str(), state.selection), ("teZ\nxt", (4, 4)));
    assert!(h.page.undo());
    assert_eq!(eval(&mut h, "f.contentDocument.body.innerHTML"), "teZxt");
}

#[derive(Clone, Default)]
struct Board(Rc<RefCell<(String, String)>>);

impl Clipboard for Board {
    fn read_text(&mut self) -> Option<String> {
        Some(self.0.borrow().0.clone()).filter(|t| !t.is_empty())
    }
    fn write_text(&mut self, text: &str) {
        *self.0.borrow_mut() = (text.to_string(), String::new());
    }
    fn read_html(&mut self) -> Option<String> {
        Some(self.0.borrow().1.clone()).filter(|t| !t.is_empty())
    }
    fn write_html(&mut self, html: &str) {
        self.0.borrow_mut().1 = html.to_string();
    }
}

#[test]
fn cut_and_paste_in_an_editing_host() {
    let mut h = page(&format!("<div id=e contenteditable>Hello <b>big</b> world</div>{LOG}<script>var ran = 0;</script>"));
    let board = Board::default();
    h.page.set_clipboard(Box::new(board.clone()));
    select(&mut h, ("e.firstChild", 3), ("e.lastChild", 3));
    assert!(h.page.cut());
    assert_eq!(*board.0.borrow(), ("lo big wo".to_string(), "lo <b>big</b> wo".to_string()));
    assert_eq!(content(&mut h), "Hel|rld");
    assert_eq!(eval(&mut h, "log.splice(0).map((l) => l.split(' ').slice(0, 2).join(' ')).join(';')"), "beforeinput deleteByCut;input deleteByCut");
    // The HTML of the clipboard comes back as nodes.
    assert!(h.page.paste());
    assert_eq!(eval(&mut h, "e.innerHTML"), "Hello <b>big</b> world");
    assert_eq!(eval(&mut h, "log.splice(0).map((l) => l.split(' ').slice(0, 2).join(' ')).join(';')"), "beforeinput insertFromPaste;input insertFromPaste");
    // Text without HTML: each line feed is a line break.
    *board.0.borrow_mut() = ("1\n2".to_string(), String::new());
    h.key("Ctrl+v");
    assert_eq!(eval(&mut h, "e.innerHTML"), "Hello <b>big</b> wo1<br>2rld");
    // The input events of a paste have the data in `dataTransfer`, and `data` is null. The object is read-only.
    eval(&mut h, "var seen = []; var keep = null; const note = (ev) => { const t = ev.dataTransfer; keep = t; t.setData('text/plain', 'no'); t.clearData();
        seen.push([ev.type, ev.data, t.types.join('+'), t.getData('text/plain'), t.getData('text/html')].join(' ')); };
        e.addEventListener('beforeinput', note); e.addEventListener('input', note); 0");
    h.key("Ctrl+v");
    assert_eq!(eval(&mut h, "seen.splice(0).join(';')"), "beforeinput  text/plain 1\n2 ;input  text/plain 1\n2 ");
    *board.0.borrow_mut() = ("bold".to_string(), "<b>bold</b>".to_string());
    assert!(h.page.paste());
    assert_eq!(eval(&mut h, "seen.splice(0).join(';')"), "beforeinput  text/plain+text/html bold <b>bold</b>;input  text/plain+text/html bold <b>bold</b>");
    // A replacement of the host has the text in `dataTransfer` too.
    assert!(h.page.replace_text("fix"));
    assert_eq!(eval(&mut h, "seen.splice(0).join(';') + ' ' + log.slice(-1)[0].split(' ').slice(0, 3).join(' ')"), "beforeinput  text/plain fix ;input  text/plain fix  input insertReplacementText null");
    // The other input events have no `dataTransfer`.
    h.text("x");
    assert_eq!(eval(&mut h, "e.removeEventListener('beforeinput', note); e.removeEventListener('input', note); log.length = 0; 0"), "0");
    assert_eq!(eval(&mut h, "var none = 'unset'; e.addEventListener('input', (ev) => { none = ev.dataTransfer; }, { once: true }); 0"), "0");
    h.text("y");
    assert_eq!(eval(&mut h, "String(none)"), "null");
    // A script makes an event with the object, and another value is an error.
    assert_eq!(
        eval(&mut h, "const dt = new DataTransfer(); dt.setData('text/plain', 'q'); const made = new InputEvent('input', { dataTransfer: dt });
            let error = ''; try { new InputEvent('input', { dataTransfer: {} }); } catch (x) { error = x.name; }
            [made.dataTransfer === dt, new InputEvent('input').dataTransfer, error].join()"),
        "true,,TypeError"
    );
    // A paste does not run a script: the page removes the elements and the attributes that run code.
    eval(&mut h, "e.innerHTML = 'ab'; getSelection().collapse(e.firstChild, 1); 0");
    *board.0.borrow_mut() = (
        "x".to_string(),
        "<script>ran = 1</script><img src=x onerror='ran = 2'><a href='javascript:ran = 3' onclick='ran = 4'>link</a><iframe srcdoc='<script>parent.ran = 5</script>'></iframe><svg><script>ran = 6</script></svg><style>div{display:none}</style><b onmouseover='ran = 7'>ok</b><a href=' JaVa\tScript:ran = 8'>l2</a><form action='javascript:ran = 9'><button formaction='javascript:ran = 10'>go</button></form><meta http-equiv=refresh content='0;url=javascript:ran = 11'><object data='javascript:ran = 12'><img src='data:image/gif;base64,AAAA' onerror='ran = 14'></object><embed src='javascript:ran = 13'>".to_string(),
    );
    assert!(h.page.paste());
    h.settle();
    let html = eval(&mut h, "e.innerHTML");
    assert_eq!(html, r#"a<img src="x"><a>link</a><svg></svg><b>ok</b><a>l2</a><form><button>go</button></form>b"#);
    h.click_id("e");
    eval(&mut h, "for (const a of e.querySelectorAll('a')) a.click(); 0");
    h.settle();
    assert_eq!(eval(&mut h, "ran"), "0");
    // A listener of the `paste` event takes the data and cancels the default action.
    eval(&mut h, "e.innerHTML = 'ab'; getSelection().collapse(e.firstChild, 1); e.addEventListener('paste', (ev) => { ev.preventDefault(); document.execCommand('insertText', false, ev.clipboardData.getData('text/plain').toUpperCase()); }); 0");
    assert!(!h.page.paste());
    assert_eq!(eval(&mut h, "e.innerHTML"), "aXb");
}

#[test]
fn an_element_that_the_user_cannot_edit_is_one_piece() {
    let mut h = page("<div id=e contenteditable>ab<span id=n contenteditable=false>NO</span>cd</div>");
    caret(&mut h, "e.lastChild", 0);
    h.key("Backspace");
    assert_eq!(content(&mut h), "ab|cd");
    // The user does not type in such an element.
    eval(&mut h, "e.innerHTML = 'ab<span id=n contenteditable=false>NO</span>cd'; getSelection().collapse(e.children[0].firstChild, 1); 0");
    h.text("x");
    assert_eq!(eval(&mut h, "e.textContent"), "abNOcd");
    // An image is one piece too.
    eval(&mut h, "e.innerHTML = 'ab<img style=\"width:20px;height:20px\">cd'; e.focus(); getSelection().collapse(e.firstChild, 2); 0");
    h.settle();
    h.key("Delete");
    assert_eq!(content(&mut h), "ab|cd");
}

#[test]
fn the_changes_of_an_edit_are_mutation_records() {
    let mut h = page("<div id=e contenteditable><p>ab</p></div><script>var records = []; new MutationObserver((list) => { for (const r of list) records.push(r.type + ' ' + r.target.nodeName); }).observe(document.getElementById('e'), { childList: true, characterData: true, subtree: true });
        var order = []; document.addEventListener('beforeinput', () => order.push('before ' + records.length)); document.addEventListener('input', () => order.push('input ' + records.length));</script>");
    caret(&mut h, "e.firstChild.firstChild", 1);
    h.text("x");
    h.settle();
    assert_eq!(eval(&mut h, "records.splice(0).join()"), "characterData #text");
    h.key("Enter");
    h.settle();
    assert_eq!(eval(&mut h, "records.splice(0).join()"), "characterData #text,childList P,childList P,childList DIV");
    // The observer runs after the edit, not in it.
    assert_eq!(eval(&mut h, "order.join()"), "before 0,input 0,before 0,input 0");
    h.page.check_incremental().unwrap();
}

/// Sets the content of the host, selects a range, runs a command, and gives the content.
fn command(h: &mut Harness, html: &str, select: &str, name: &str, value: &str) -> String {
    eval(h, &format!("e.innerHTML = {html:?}; e.focus(); {select}; window.ok = document.execCommand({name:?}, false, {value:?}); 0"));
    h.settle();
    eval(h, "(window.ok ? '' : 'false ') + e.innerHTML")
}

/// The selection of the text from `a` to `b` of the first text node of the host.
fn text(a: usize, b: usize) -> String {
    format!("getSelection().setBaseAndExtent(e.firstChild, {a}, e.firstChild, {b})")
}

#[test]
fn the_commands_for_inline_formats() {
    let mut h = page(&format!("<div id=e contenteditable>x</div>{LOG}"));
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "strikeThrough", ""), "a<s>bc</s>d");
    assert_eq!(eval(&mut h, "[document.queryCommandState('strikeThrough'), document.queryCommandValue('strikethrough'), log.splice(0).join()]"), "true,true,input formatStrikeThrough null false");
    assert_eq!(eval(&mut h, "document.execCommand('strikeThrough'); e.innerHTML"), "abcd");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "subscript", ""), "a<sub>bc</sub>d");
    // Text is not below and above the line at the same time.
    assert_eq!(eval(&mut h, "document.execCommand('superscript'); [e.innerHTML, document.queryCommandState('subscript'), document.queryCommandState('superscript')]"), "a<sup>bc</sup>d,false,true");
    eval(&mut h, "log.length = 0");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "foreColor", "red"), r#"a<font color="red">bc</font>d"#);
    h.settle();
    assert_eq!(eval(&mut h, "[document.queryCommandValue('foreColor'), log.splice(0).join()]"), r#"rgb(255, 0, 0),input formatFontColor "red" false"#);
    // A hexadecimal color without the number sign gets one. A value that is not a color does nothing.
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "foreColor", "00f"), r##"a<font color="#00f">bc</font>d"##);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "foreColor", "no color"), "false abcd");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "backColor", "yellow"), r#"a<span style="background-color: yellow;">bc</span>d"#);
    h.settle();
    assert_eq!(eval(&mut h, "[document.queryCommandValue('backColor'), document.queryCommandValue('hiliteColor')].join(';')"), "rgb(255, 255, 0);rgb(255, 255, 0)");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "hiliteColor", "#0f0"), r##"a<span style="background-color: #0f0;">bc</span>d"##);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "fontName", "Courier"), r#"a<font face="Courier">bc</font>d"#);
    h.settle();
    assert_eq!(eval(&mut h, "document.queryCommandValue('fontName')"), "Courier");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "fontSize", "5"), r#"a<font size="5">bc</font>d"#);
    h.settle();
    assert_eq!(eval(&mut h, "document.queryCommandValue('fontSize')"), "5");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "fontSize", "9"), r#"a<font size="7">bc</font>d"#);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "fontSize", "big"), "false abcd");
    // `removeFormat` takes the elements of the formats away, and it keeps the others.
    assert_eq!(command(&mut h, "a<b>b<i>c</i></b><a href=x><font color=red>d</font></a>e", "getSelection().selectAllChildren(e)", "removeFormat", ""), r#"abc<a href="x">d</a>e"#);
    assert_eq!(eval(&mut h, "log.splice(0).pop()"), "input formatRemove null false");

    // `styleWithCSS`: the commands write `span` elements with styles.
    assert_eq!(eval(&mut h, "[document.queryCommandState('styleWithCSS'), document.execCommand('styleWithCSS', false, 'true'), document.queryCommandState('styleWithCSS'), document.queryCommandValue('styleWithCSS')]"), "false,true,true,true");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "bold", ""), r#"a<span style="font-weight: bold;">bc</span>d"#);
    h.settle();
    assert_eq!(eval(&mut h, "document.queryCommandState('bold') + ' ' + (document.execCommand('bold'), e.innerHTML)"), "true abcd");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "foreColor", "red"), r#"a<span style="color: red;">bc</span>d"#);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "fontSize", "1"), r#"a<span style="font-size: x-small;">bc</span>d"#);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "fontName", "serif"), r#"a<span style="font-family: serif;">bc</span>d"#);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "strikeThrough", ""), r#"a<span style="text-decoration-line: line-through;">bc</span>d"#);
    assert_eq!(eval(&mut h, "[document.execCommand('styleWithCSS', false, 'false'), document.queryCommandState('styleWithCSS')]"), "true,false");
}

#[test]
fn the_commands_for_links_and_inserted_elements() {
    let mut h = page(&format!("<div id=e contenteditable>x</div>{LOG}<script>var ran = 0;</script>"));
    assert_eq!(command(&mut h, "ab<b>cd</b>e", "getSelection().setBaseAndExtent(e.firstChild, 1, e.lastChild, 0)", "createLink", "http://a.test/p"), r#"a<a href="http://a.test/p">b</a><b><a href="http://a.test/p">cd</a></b>e"#);
    assert_eq!(eval(&mut h, "log.splice(0).join()"), r#"input insertLink "http://a.test/p" false"#);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "createLink", ""), "false abcd");
    // A new link replaces the link of the text.
    assert_eq!(command(&mut h, "a<a href=old>bc</a>d", "getSelection().selectAllChildren(e.children[0])", "createLink", "new"), r#"a<a href="new">bc</a>d"#);
    assert_eq!(command(&mut h, "a<a href=x>b<i>c</i></a>d", "getSelection().setBaseAndExtent(e.firstChild, 0, e.lastChild, 1)", "unlink", ""), "ab<i>c</i>d");
    // A collapsed selection in a link takes the link away.
    assert_eq!(command(&mut h, "a<a href=x>bc</a>d", "getSelection().collapse(e.children[0].firstChild, 1)", "unlink", ""), "abcd");
    // The URL of a link and of an image is content: the command runs no script, and the markup in a value
    // makes no element.
    let html = command(&mut h, "abcd", &text(1, 3), "createLink", "javascript:ran = 1");
    assert_eq!(html, r#"a<a href="javascript:ran = 1">bc</a>d"#);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "createLink", "\"><img src=x onerror='ran = 2'>"), "a<a href=\"&quot;&gt;&lt;img src=x onerror='ran = 2'&gt;\">bc</a>d");
    assert_eq!(command(&mut h, "abcd", &text(2, 2), "insertImage", "javascript:ran = 3"), r#"ab<img src="javascript:ran = 3">cd"#);
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "insertImage", "\" onerror=\"ran = 4"), "a<img src=\"&quot; onerror=&quot;ran = 4\">d");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "fontName", "x\" onmouseover=\"ran = 5"), "a<font face=\"x&quot; onmouseover=&quot;ran = 5\">bc</font>d");
    h.settle();
    assert_eq!(eval(&mut h, "ran"), "0");
    assert_eq!(command(&mut h, "abcd", &text(2, 2), "insertImage", ""), "false abcd");
    eval(&mut h, "log.length = 0");
    // A rule splits the block of the caret.
    assert_eq!(command(&mut h, "<p>abcd</p>", "getSelection().collapse(e.firstChild.firstChild, 2)", "insertHorizontalRule", ""), "<p>ab</p><hr><p>cd</p>");
    assert_eq!(eval(&mut h, "log.splice(0).join()"), "input insertHorizontalRule null false");
    assert_eq!(command(&mut h, "abcd", &text(1, 3), "insertHorizontalRule", ""), "a<hr>d");
    // Each command is one step of the history.
    assert_eq!(eval(&mut h, "document.execCommand('undo'); e.innerHTML"), "abcd");
    assert_eq!(eval(&mut h, "document.execCommand('redo'); e.innerHTML"), "a<hr>d");
}

#[test]
fn the_commands_for_blocks() {
    let mut h = page(&format!("<div id=e contenteditable>x</div>{LOG}"));
    let all = "getSelection().selectAllChildren(e)";
    let first = "getSelection().collapse(e.firstChild.firstChild, 1)";
    assert_eq!(command(&mut h, "<p>one</p><p>two</p>", first, "formatBlock", "h2"), "<h2>one</h2><p>two</p>");
    assert_eq!(eval(&mut h, "[document.queryCommandValue('formatBlock'), getSelection().anchorNode.data, getSelection().anchorOffset]"), "h2,one,1");
    assert_eq!(command(&mut h, "<p>one</p><p>two</p>", all, "formatBlock", "<PRE>"), "<pre>one</pre><pre>two</pre>");
    assert_eq!(command(&mut h, "<p>one</p>", first, "formatBlock", "span"), "false <p>one</p>");
    // Inline content of the host goes into a block for each line.
    assert_eq!(command(&mut h, "one<br>two", all, "formatBlock", "p"), "<p>one</p><p>two</p>");
    assert_eq!(command(&mut h, "<ul><li>one</li></ul>", "getSelection().collapse(e.firstChild.firstChild.firstChild, 1)", "formatBlock", "h3"), "<ul><li><h3>one</h3></li></ul>");

    assert_eq!(command(&mut h, "<p>one</p><p>two</p><p>three</p>", "getSelection().setBaseAndExtent(e.children[0].firstChild, 1, e.children[1].firstChild, 1)", "insertUnorderedList", ""), "<ul><li>one</li><li>two</li></ul><p>three</p>");
    assert_eq!(eval(&mut h, "[document.queryCommandState('insertUnorderedList'), document.queryCommandState('insertOrderedList'), document.queryCommandValue('insertUnorderedList'), log.splice(0).pop()]"), "true,false,true,input insertUnorderedList null false");
    // The other kind of list takes the items.
    assert_eq!(eval(&mut h, "document.execCommand('insertOrderedList'); e.innerHTML"), "<ol><li>one</li><li>two</li></ol><p>three</p>");
    // The same command again takes the list away.
    assert_eq!(eval(&mut h, "document.execCommand('insertOrderedList'); e.innerHTML"), "<div>one</div><div>two</div><p>three</p>");
    assert_eq!(command(&mut h, "one<br>two", "getSelection().collapse(e.lastChild, 1)", "insertOrderedList", ""), "one<br><ol><li>two</li></ol>");
    assert_eq!(command(&mut h, "<ul><li>one</li><li>two</li><li>three</li></ul>", "getSelection().collapse(e.firstChild.children[1].firstChild, 1)", "insertUnorderedList", ""), "<ul><li>one</li></ul><div>two</div><ul><li>three</li></ul>");

    assert_eq!(command(&mut h, "<p>one</p><p>two</p>", all, "indent", ""), "<blockquote><p>one</p><p>two</p></blockquote>");
    assert_eq!(eval(&mut h, "log.splice(0).pop()"), "input formatIndent null false");
    assert_eq!(command(&mut h, "<blockquote><p>one</p><p>two</p></blockquote>", "getSelection().collapse(e.firstChild.lastChild.firstChild, 1)", "outdent", ""), "<blockquote><p>one</p></blockquote><p>two</p>");
    assert_eq!(command(&mut h, "<p>one</p>", first, "outdent", ""), "<p>one</p>");
    // An item of a list goes one level in, and out again.
    let second = "getSelection().collapse(e.firstChild.children[1].firstChild, 1)";
    assert_eq!(command(&mut h, "<ul><li>one</li><li>two</li></ul>", second, "indent", ""), "<ul><li>one</li><ul><li>two</li></ul></ul>");
    assert_eq!(eval(&mut h, "document.execCommand('outdent'); e.innerHTML"), "<ul><li>one</li><li>two</li></ul>");
    assert_eq!(eval(&mut h, "document.execCommand('outdent'); e.innerHTML"), "<ul><li>one</li></ul><div>two</div>");
    assert_eq!(eval(&mut h, "document.execCommand('styleWithCSS', false, true); 0"), "0");
    assert_eq!(command(&mut h, "<p>one</p>", first, "indent", ""), r#"<div style="margin-left: 40px;"><p>one</p></div>"#);
    assert_eq!(eval(&mut h, "document.execCommand('outdent'); document.execCommand('styleWithCSS', false, false); e.innerHTML"), "<p>one</p>");

    assert_eq!(command(&mut h, "<p>one</p><p style='color: red'>two</p>", all, "justifyCenter", ""), r#"<p style="text-align: center;">one</p><p style="color: red; text-align: center;">two</p>"#);
    h.settle();
    assert_eq!(eval(&mut h, "['justifyCenter', 'justifyLeft', 'justifyRight', 'justifyFull'].map((c) => document.queryCommandState(c)) + ' ' + document.queryCommandValue('justifyCenter') + ' ' + log.splice(0).pop()"), "true,false,false,false true input formatJustifyCenter null false");
    assert_eq!(eval(&mut h, "document.execCommand('justifyRight'); e.innerHTML"), r#"<p style="text-align: right;">one</p><p style="color: red; text-align: right;">two</p>"#);
    assert_eq!(command(&mut h, "one", "getSelection().collapse(e.firstChild, 1)", "justifyFull", ""), r#"<div style="text-align: justify;">one</div>"#);
    assert_eq!(command(&mut h, "<p>one</p>", first, "justifyLeft", ""), r#"<p style="text-align: left;">one</p>"#);

    // `defaultParagraphSeparator` names the element of a new block.
    assert_eq!(eval(&mut h, "[document.queryCommandValue('defaultParagraphSeparator'), document.execCommand('defaultParagraphSeparator', false, 'span'), document.execCommand('defaultParagraphSeparator', false, 'P'), document.queryCommandValue('defaultParagraphSeparator')]"), "div,false,true,p");
    assert_eq!(command(&mut h, "one", "getSelection().collapse(e.firstChild, 1)", "insertParagraph", ""), "o<p>ne</p>");
    assert_eq!(command(&mut h, "<ul><li>one</li></ul>", "getSelection().collapse(e.firstChild.firstChild.firstChild, 1)", "insertUnorderedList", ""), "<p>one</p>");
    eval(&mut h, "document.execCommand('defaultParagraphSeparator', false, 'div')");
}

#[test]
fn the_new_commands_are_supported_and_need_a_host_with_formats() {
    let mut h = page("<div id=e contenteditable>abcd</div><div id=t contenteditable=plaintext-only>abcd</div><p id=p>text</p>");
    let names = "['createLink', 'unlink', 'insertOrderedList', 'insertUnorderedList', 'indent', 'outdent', 'formatBlock', 'removeFormat', 'strikeThrough', 'subscript', 'superscript', 'justifyLeft', 'justifyCenter', 'justifyRight', 'justifyFull', 'foreColor', 'backColor', 'hiliteColor', 'fontName', 'fontSize', 'insertHorizontalRule', 'insertImage', 'styleWithCSS', 'defaultParagraphSeparator']";
    assert_eq!(eval(&mut h, &format!("{names}.every((c) => document.queryCommandSupported(c))")), "true");
    // Without a selection in an editing host, the commands do nothing.
    eval(&mut h, "getSelection().setBaseAndExtent(p.firstChild, 1, p.firstChild, 3); 0");
    assert_eq!(eval(&mut h, &format!("{names}.filter((c) => document.queryCommandEnabled(c) || (c !== 'styleWithCSS' && c !== 'defaultParagraphSeparator' && document.execCommand(c, false, 'h1'))).join()")), "styleWithCSS,defaultParagraphSeparator");
    assert_eq!(eval(&mut h, "p.innerHTML"), "text");
    // A host for plain text takes no format.
    eval(&mut h, "t.focus(); getSelection().setBaseAndExtent(t.firstChild, 1, t.firstChild, 3); 0");
    assert_eq!(eval(&mut h, &format!("{names}.filter((c) => c !== 'styleWithCSS' && c !== 'defaultParagraphSeparator' && (document.queryCommandEnabled(c) || document.execCommand(c, false, 'red'))).join()")), "");
    assert_eq!(eval(&mut h, "t.innerHTML"), "abcd");
    // A command of a script gives no `beforeinput` event, and its `input` event is not cancelable.
    assert_eq!(
        eval(&mut h, "var seen = []; for (const type of ['beforeinput', 'input']) e.addEventListener(type, (ev) => seen.push(ev.type + ' ' + ev.inputType + ' ' + ev.cancelable));
            e.focus(); getSelection().setBaseAndExtent(e.firstChild, 1, e.firstChild, 3); document.execCommand('indent'); seen.join()"),
        "input formatIndent false"
    );
}
