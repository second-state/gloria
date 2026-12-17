//! The Navigation API between documents, for the actions of the user, and against scripts that attack it. The behavior
//! in one document is in `crates/gloria-ref/tests/chrome/navigation.html`, whose lines Chrome writes.

mod common;

use common::{empty, harness, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, code: &str) -> String {
    h.page.eval_in_frame(0, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// `list()` is the list of the entries, and `log` has the events of `navigation` of the document.
const TOOLS: &str = "<script>
const short = (u) => u === null ? null : u.replace('http://', '').replace('.test', '');
const entry = (e) => e === null ? null : [short(e.url), e.index, e.sameDocument, e.getState() ?? null].join();
const list = () => navigation.entries().map(entry);
var log = [];
navigation.addEventListener('navigate', (e) => log.push([e.navigationType, short(e.destination.url), e.destination.index, e.canIntercept, e.cancelable, e.userInitiated, e.sourceElement && e.sourceElement.id, e.formData && [...e.formData].join('+'), e.downloadRequest, e.info ?? null].join()));
navigation.addEventListener('navigateerror', (e) => log.push('error ' + e.error.name));
navigation.addEventListener('navigatesuccess', (e) => log.push('success'));
navigation.addEventListener('currententrychange', (e) => log.push('change ' + e.navigationType));
</script>";

fn doc(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>"))
}

/// A page at `http://a.test/1` whose links go to `http://a.test/2` and `http://b.test/`.
fn site() -> Harness {
    let mut h = empty();
    for path in ["/1", "/2", "/3"] {
        h.net.respond("GET", &format!("{A}{path}"), doc("<a id=next href=/2>AAAA</a><br><a id=other href=http://b.test/>AAAA</a><br><a id=part href=#part>AAAA</a><br><a id=file href=/file download=f.txt>AAAA</a><form id=f method=post action=/2><input name=q value=1><button id=b name=s value=2>go</button></form>"));
    }
    h.net.respond("POST", &format!("{A}/2"), doc(""));
    h.net.respond("GET", &format!("{B}/"), doc(""));
    h.net.respond("GET", &format!("{A}/none"), ScriptedResponse::new(204, "text/plain", b""));
    h.net.respond("GET", &format!("{A}/file"), ScriptedResponse::new(200, "text/plain", b"text"));
    h.page.navigate(&format!("{A}/1"));
    settle(&mut h);
    h
}

#[test]
fn the_entries_keep_their_names_and_their_states_in_the_next_documents() {
    let mut h = site();
    let start = eval(&mut h, "globalThis.first = navigation.currentEntry; return [list(), navigation.activation.navigationType, navigation.activation.from, navigation.activation.entry === first, first.key, first.id]");
    let names: Vec<String> = start.split('"').filter(|s| s.len() == 36).map(str::to_string).collect();
    assert!(start.starts_with(r#"[["a/1,0,true,"],"push",null,true,""#), "{start}");
    // The state goes with the entry. Chrome 159 loses it here: the standard keeps it.
    eval(&mut h, "navigation.updateCurrentEntry({ state: 'one' }); navigation.navigate('/2', { state: new Map([[1, 2]]), info: 'i' }); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [short(location.href), log]"), r#"["a/2",[]]"#);
    assert_eq!(eval(&mut h, "const s = navigation.currentEntry.getState(); return [list(), s instanceof Map, s.get(1)]"), r#"[["a/1,0,false,one","a/2,1,true,[object Map]"],true,2]"#);
    assert_eq!(eval(&mut h, "const a = navigation.activation; return [a.navigationType, entry(a.from), a.from === navigation.entries()[0], navigation.canGoBack, navigation.canGoForward]"), r#"["push","a/1,0,false,one",true,true,false]"#);
    // A replacement keeps the key.
    let before = eval(&mut h, "return [navigation.currentEntry.key, navigation.currentEntry.id]");
    h.page.eval("location.replace('/3')").unwrap();
    settle(&mut h);
    let after = eval(&mut h, "return [navigation.currentEntry.key, navigation.currentEntry.id]");
    assert_eq!(before[..39], after[..39]);
    assert_ne!(before, after);
    assert_eq!(eval(&mut h, "const a = navigation.activation; return [list(), a.navigationType, entry(a.from), log]"), r#"[["a/1,0,false,one","a/3,1,true,"],"replace","a/2,-1,false,",[]]"#);
    // A reload keeps the entry, and it can change the state.
    h.page.eval("navigation.reload({ state: 'again', info: 4 }); 0").unwrap();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [list(), navigation.activation.navigationType, navigation.activation.from === navigation.currentEntry]"), r#"[["a/1,0,false,one","a/3,1,true,again"],"reload",true]"#);
    assert_eq!(eval(&mut h, "return [navigation.currentEntry.key, navigation.currentEntry.id]"), after);
    // A traversal to another document, by the API.
    h.page.eval(&format!("navigation.traverseTo('{}'); 0", names[0])).unwrap();
    settle(&mut h);
    assert_eq!(eval(&mut h, "const e = navigation.currentEntry; return [list(), e.key, e.id, navigation.activation.navigationType, navigation.canGoForward]"), format!(r#"[["a/1,0,true,one","a/3,1,false,again"],"{}","{}","traverse",true]"#, names[0], names[1]));
}

#[test]
fn a_listener_cancels_or_takes_a_navigation_of_the_user() {
    let mut h = site();
    eval(&mut h, "navigation.onnavigate = (e) => e.preventDefault(); return 0");
    h.click_id("next");
    settle(&mut h);
    h.click_id("part");
    settle(&mut h);
    h.click_id("b");
    settle(&mut h);
    h.click_id("file");
    settle(&mut h);
    let lines = eval(&mut h, "const l = log; log = []; return [short(location.href), l]");
    assert_eq!(lines, r#"["a/1",["push,a/2,-1,true,true,true,next,,,","error AbortError","push,a/1#part,-1,true,true,true,part,,,","error AbortError","push,a/2,-1,true,true,true,b,q,1+s,2,,","error AbortError","push,a/file,-1,true,true,true,file,,f.txt,","error AbortError"]]"#);
    assert_eq!(h.net.take_requests().len(), 1);
    // The listener takes the link and the form: the document stays, and it has the new URL.
    eval(&mut h, "navigation.onnavigate = (e) => e.intercept({ async handler() { log.push('handler ' + short(location.href)); } }); return 0");
    h.click_id("next");
    settle(&mut h);
    h.page.eval("document.getElementById('f').requestSubmit(); 0").unwrap();
    settle(&mut h);
    let lines = eval(&mut h, "const l = log; log = []; return [list(), l]");
    assert_eq!(lines, r#"[["a/1,0,true,","a/2,1,true,","a/2,2,true,"],["push,a/2,-1,true,true,true,next,,,","change push","handler a/2","success","push,a/2,-1,true,true,false,f,q,1,,","change push","handler a/2","success"]]"#);
    assert_eq!(h.page.history().0.len(), 3);
    assert!(h.net.take_requests().is_empty());
    // A document of another origin: the listener can only cancel.
    eval(&mut h, "navigation.onnavigate = (e) => { try { e.intercept(); } catch (x) { log.push(x.name); } }; return 0");
    h.click_id("other");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [list(), navigation.activation.from, log]"), r#"[["b/,0,true,"],null,[]]"#);
}

#[test]
fn the_user_leaves_a_document_that_cancels_each_traversal() {
    let mut h = site();
    h.page.navigate(&format!("{A}/2"));
    settle(&mut h);
    // The navigation of the host has no event for the document that goes away.
    eval(&mut h, "navigation.onnavigate = (e) => e.preventDefault(); history.pushState(1, '', '#a'); return 0");
    assert_eq!(h.page.history().1, 1);
    eval(&mut h, "navigation.onnavigate = null; history.pushState(1, '', '#a'); navigation.onnavigate = (e) => e.preventDefault(); return 0");
    eval(&mut h, "log = []; return 0");
    // Without an action of the user, the listener cannot hold the user of the host.
    h.page.go_back();
    settle(&mut h);
    assert_eq!((eval(&mut h, "const l = log; log = []; return l"), h.page.history().1), (r#"["traverse,a/2,1,true,false,true,,,,","change traverse","success"]"#.to_string(), 1));
    // One action gives one canceled traversal.
    h.click_id("part");
    h.page.go_back();
    settle(&mut h);
    assert_eq!(h.page.history().1, 1);
    assert_eq!(eval(&mut h, "const l = log; log = []; return l.slice(-2)"), r#"["traverse,a/1,0,false,true,true,,,,","error AbortError"]"#);
    h.page.go_back();
    settle(&mut h);
    assert_eq!((h.page.history().1, eval(&mut h, "return short(location.href)")), (0, r#""a/1""#.to_string()));
}

#[test]
fn a_navigation_without_a_document_rejects_the_promises() {
    let mut h = site();
    let watch = "const w = (name, r) => { for (const k of ['committed', 'finished']) r[k].then(() => log.push(name + k), (e) => log.push(name + k + e.name)); };";
    eval(&mut h, &format!("{watch} w('a ', navigation.navigate('/none')); return 0"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "const l = log; log = []; return l"), r#"["push,a/none,-1,true,true,false,,,,","error AbortError","a committedAbortError","a finishedAbortError"]"#);
    // `stop()` of a script and of the host.
    h.net.hold("GET", &format!("{A}/2"));
    for stop in [true, false] {
        eval(&mut h, &format!("{watch} w('b ', navigation.navigate('/2')); return 0"));
        settle(&mut h);
        if stop {
            h.page.eval("stop()").unwrap();
        } else {
            h.page.stop();
        }
        assert_eq!(eval(&mut h, "const l = log; log = []; return l"), r#"["push,a/2,-1,true,true,false,,,,","error AbortError","b committedAbortError","b finishedAbortError"]"#);
    }
    // The document goes away in the call: `unload` listeners cannot navigate.
    h.net.release("GET", &format!("{A}/2"));
    eval(&mut h, "onpagehide = () => { navigation.navigate('/3').committed.catch((e) => sessionStorage.setItem('e', e.name)); }; return 0");
    h.page.navigate(&format!("{A}/2"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [short(location.href), sessionStorage.getItem('e')]"), r#"["a/2","InvalidStateError"]"#);
}

#[test]
fn entries_of_another_origin_do_not_show() {
    let mut h = site();
    h.page.eval("navigation.updateCurrentEntry({ state: 'secret' }); history.pushState('secret', '', '#x'); navigation.updateCurrentEntry({ state: 'secret' }); location.href = 'http://b.test/'").unwrap();
    settle(&mut h);
    h.page.eval("history.pushState(1, '', '/b2')").unwrap();
    assert_eq!(eval(&mut h, "return [history.length, list(), navigation.canGoBack, navigation.canGoForward]"), r#"[4,["b/,0,true,","b/b2,1,true,"],true,false]"#);
    // The key of an entry of the other origin names nothing here, and a traversal to it gives no event.
    h.page.eval("log = []; navigation.onnavigate = () => sessionStorage.setItem('seen', (sessionStorage.getItem('seen') || '') + 'x'); history.go(-3)").unwrap();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [short(location.href), list(), navigation.canGoForward, navigation.activation.from]"), r#"["a/1",["a/1,0,true,secret","a/1#x,1,false,secret"],true,null]"#);
    for _ in 0..2 {
        h.page.go_forward();
        settle(&mut h);
    }
    assert_eq!(eval(&mut h, "return [short(location.href), list(), sessionStorage.getItem('seen')]"), r#"["b/",["b/,0,true,","b/b2,1,false,"],null]"#);
}

/// The frame has its own session history, and a document around it does not read it.
#[test]
fn a_frame_gives_nothing_to_another_origin() {
    let mut h = empty();
    h.net.respond("GET", &format!("{B}/f"), doc(""));
    h.net.respond("GET", &format!("{B}/g"), doc(""));
    h.net.respond("GET", &format!("{A}/"), doc("<iframe name=f src=http://b.test/f></iframe>"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "let r; try { r = typeof frames[0].navigation; } catch (e) { r = e.name; } return r"), r#""SecurityError""#);
    assert_eq!(eval_frame(&mut h, "let r; try { r = typeof parent.navigation; } catch (e) { r = e.name; } return [r, list()]"), r#"["SecurityError",["b/f,0,true,"]]"#);
    // The document around the frame navigates it: the frame learns only that its fragment changed.
    h.page.eval("frames[0].location.href = 'http://b.test/f#x'; 0").unwrap();
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, "const l = log; log = []; return l"), r#"["push,b/f#x,-1,true,true,false,,,,","change push","success"]"#);
    eval_frame(&mut h, "navigation.onnavigate = (e) => { sessionStorage.setItem('seen', 1); e.preventDefault(); }; return 0");
    h.page.eval("frames[0].location.href = 'http://b.test/g'; 0").unwrap();
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, "return [short(location.href), sessionStorage.getItem('seen'), navigation.activation.from && navigation.activation.from.index]"), r#"["b/g",null,1]"#);
}

#[test]
fn a_document_with_an_opaque_origin_has_no_entries() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/f"), doc("<script>var all = [navigation.entries().length, navigation.currentEntry, navigation.activation, navigation.canGoBack]; navigation.traverseTo('x').committed.catch((e) => all.push(e.name)); try { navigation.updateCurrentEntry({ state: 1 }); } catch (e) { all.push(e.name); } navigation.navigate('#x'); </script>"));
    h.net.respond("GET", &format!("{A}/"), doc("<iframe sandbox=allow-scripts src=/f></iframe>"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    assert_eq!(h.page.eval_in_frame(0, "JSON.stringify([all, location.hash, log])").unwrap(), r##"[[0,null,null,false,"InvalidStateError","InvalidStateError"],"#x",[]]"##);
    // The first document of a frame has no entry. Its first navigation makes one.
    let mut h = harness("<!doctype html><body></body>");
    h.net.respond("GET", "http://app.test/in", doc(""));
    assert_eq!(eval(&mut h, "const f = document.body.appendChild(document.createElement('iframe')); globalThis.n = f.contentWindow.navigation; const r = [n.entries().length, n.currentEntry]; n.navigate('/in'); return r"), "[0,null]");
    // A frame that went away.
    eval(&mut h, "document.querySelector('iframe').remove(); return 0");
    assert_eq!(eval(&mut h, "n.navigate('/in'); n.back(); return [n.entries().length, n.currentEntry, n.canGoBack]"), "[0,null,false]");
}

#[test]
fn the_states_count_in_the_budget_of_the_session_history() {
    let mut h = harness("<!doctype html><body></body>");
    h.page.set_history_limit(7 << 20);
    let base = h.page.history_memory();
    // Each new state takes the place of the old one, in one task and in many.
    eval(&mut h, "for (let i = 0; i < 50; i++) navigation.updateCurrentEntry({ state: i + 'x'.repeat(1 << 20) }); return 0");
    for _ in 0..10 {
        eval(&mut h, "navigation.updateCurrentEntry({ state: 'x'.repeat(2 << 20) }); history.replaceState('y'.repeat(1 << 20), ''); navigation.updateCurrentEntry({ state: 'x'.repeat(2 << 20) }); return 0");
        h.settle();
    }
    let used = h.page.history_memory() - base;
    assert!(used > 3 << 20 && used < (3 << 20) + 10_000, "{used}");
    let fails = "const fails = (f) => { try { f(); } catch (e) { return e.name; } };";
    assert_eq!(eval(&mut h, &format!("{fails} return [fails(() => navigation.updateCurrentEntry({{ state: 'x'.repeat(8 << 20) }})), fails(() => navigation.updateCurrentEntry({{ state: 'x'.repeat(17 << 20) }})), navigation.currentEntry.getState().length]")), format!(r#"["DataCloneError","DataCloneError",{}]"#, 2 << 20));
    // A navigation whose state has no room changes nothing.
    eval(&mut h, "globalThis.seen = []; const r = navigation.navigate('#big', { state: 'x'.repeat(8 << 20) }); r.committed.catch((e) => seen.push(e.name)); r.finished.catch((e) => seen.push(e.name)); return 0");
    assert_eq!(eval(&mut h, "return [seen, location.hash, navigation.entries().length]"), r#"[["DataCloneError","DataCloneError"],"",1]"#);
    eval(&mut h, "seen = []; navigation.onnavigateerror = (e) => seen.push(e.error.name); const r = navigation.navigate('/next', { state: 'x'.repeat(8 << 20) }); r.committed.catch((e) => seen.push(e.name)); r.finished.catch((e) => seen.push(e.name)); return 0");
    assert_eq!(eval(&mut h, "return seen"), r#"["DataCloneError","DataCloneError","DataCloneError"]"#);
    // The session history keeps its limit, and the entries that went away get their event.
    eval(&mut h, "globalThis.gone = 0; navigation.currentEntry.ondispose = () => gone++; for (let i = 0; i < 200; i++) navigation.navigate('#' + i, { state: i }); return 0");
    h.settle();
    eval(&mut h, "navigation.navigate('#end'); return 0");
    assert_eq!(eval(&mut h, "return [navigation.entries().length, navigation.currentEntry.index, navigation.entries()[0].getState(), gone]"), "[50,49,151,1]");
}

/// A listener and a getter that run other navigations in the call.
#[test]
fn a_script_that_navigates_in_the_call_does_not_break_the_list() {
    let mut h = site();
    eval(&mut h, "let n = 0; navigation.onnavigate = () => { if (n++ < 5) history.pushState(n, '', '#' + n); }; log = []; navigation.navigate('#end').committed.catch(() => {}); return 0");
    settle(&mut h);
    let seen = eval(&mut h, "navigation.onnavigate = null; return [list(), location.hash]");
    assert_eq!((h.page.history().0.len(), seen.as_str()), (2, r##"[["a/1,0,true,","a/1#5,1,true,"],"#5"]"##));
    // A recursion without an end is an error of the script, and the page goes on.
    eval(&mut h, "globalThis.depth = 0; navigation.onnavigate = () => { depth++; history.replaceState(null, '', '#r'); }; try { history.replaceState(null, '', '#q'); } catch (e) { globalThis.error = e.name; } navigation.onnavigate = null; return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return depth > 10"), "true");
    // Getters of the options that navigate, and an entry that goes away in its own events.
    eval(&mut h, "navigation.navigate('#g', { get state() { history.pushState(1, '', '#h'); return 1; } }); for (const e of navigation.entries()) e.ondispose = () => history.pushState(2, '', '#i'); navigation.traverseTo(navigation.entries()[0].key); return 0");
    settle(&mut h);
    eval(&mut h, "history.pushState(3, '', '#j'); return 0");
    settle(&mut h);
    let (count, index) = (h.page.history().0.len(), h.page.history().1);
    assert_eq!(eval(&mut h, "return [navigation.entries().length, navigation.currentEntry.index, location.hash]"), format!(r##"[{count},{index},"#i"]"##));
    // The listener removes the frame whose navigation runs.
    h.net.respond("GET", &format!("{A}/f"), doc("<a id=l href=#x>x</a>"));
    eval(&mut h, "const f = document.body.appendChild(document.createElement('iframe')); f.src = '/f'; f.id = 'fr'; return 0");
    settle(&mut h);
    eval(&mut h, "const f = document.getElementById('fr'), n = f.contentWindow.navigation; n.onnavigate = (e) => { f.remove(); e.intercept({ handler() {} }); }; f.contentDocument.getElementById('l').click(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.querySelector('iframe')"), "null");
}

/// A listener that takes a traversal waits for a handler, and the page removes the entry in the meantime.
#[test]
fn an_entry_that_goes_away_before_the_traversal_rejects_it() {
    let mut h = site();
    eval(&mut h, "for (const x of 'abc') history.pushState(null, '', '#' + x); navigation.onnavigate = (e) => { if (e.navigationType === 'traverse') e.intercept({ precommitHandler: () => new Promise((r) => setTimeout(r, 30)) }); }; globalThis.seen = []; history.back(); return 0");
    h.settle();
    eval(&mut h, "navigation.onnavigate = null; const r = navigation.forward; navigation.back().committed.then(() => seen.push('ok'), (e) => seen.push(e.name)); history.pushState(null, '', '#d'); return 0");
    settle(&mut h);
    assert_eq!(h.page.history().0.len(), eval(&mut h, "return navigation.entries().length").parse::<usize>().unwrap());
    // A key of a script that is not a key.
    assert_eq!(eval(&mut h, "for (const k of ['', 'x', '0', '00000000-0000-0000-0000-000000000000', 'é'.repeat(1000)]) navigation.traverseTo(k).finished.catch((e) => seen.push(e.name)); return seen.length"), "1");
    assert_eq!(eval(&mut h, "return seen.slice(1).join()"), r#""InvalidStateError,InvalidStateError,InvalidStateError,InvalidStateError,InvalidStateError""#);
}

/// The page keeps the state of `history.state` apart from the state of the Navigation API.
#[test]
fn the_two_states_of_an_entry_do_not_mix() {
    let mut h = site();
    eval(&mut h, "history.replaceState('h', ''); navigation.updateCurrentEntry({ state: 'n' }); return 0");
    assert_eq!(eval(&mut h, "return [history.state, navigation.currentEntry.getState()]"), r#"["h","n"]"#);
    h.page.reload();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [history.state, navigation.currentEntry.getState()]"), r#"["h","n"]"#);
    eval(&mut h, "navigation.navigate('#x', { state: 'm' }); return 0");
    assert_eq!(eval(&mut h, "return [history.state, navigation.currentEntry.getState(), navigation.currentEntry.getState() === navigation.currentEntry.getState()]"), r#"[null,"m",true]"#);
    h.page.go_back();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [history.state, navigation.currentEntry.getState()]"), r#"["h","n"]"#);
}
