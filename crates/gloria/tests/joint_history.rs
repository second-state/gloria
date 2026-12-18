//! The joint session history of a page (`crate::joint`): one list of steps for the top frame and its frames. The
//! expected lines are the lines of Chrome 159 for the same page, with one entry less at the start (Chrome has an entry
//! of `about:blank` before the page). The last tests are attack tests: a document of another origin gets the number of
//! steps, and no URL and no state of another document.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn settle(h: &mut Harness) {
    for _ in 0..8 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// A frame writes its events into the log of the top document, if it can reach it, and into its own `log`.
const CHILD: &str = "<!doctype html><script>
var log = [];
const note = (t) => { log.push(t); try { top.note(t); } catch (e) {} };
const here = () => location.pathname.slice(1) + location.search + location.hash;
addEventListener('popstate', (e) => note(here() + ' popstate ' + JSON.stringify(e.state)));
addEventListener('hashchange', () => note(here() + ' hashchange'));
addEventListener('pageshow', () => note(here() + ' pageshow'));
</script>";

/// The page of Chrome: `F()` is the frame of the same origin, and `where()` is the URL part and `history.length` of the
/// top document and of that frame.
const TOP: &str = "<!doctype html><script>
var log = [];
function note(t) { log.push(t); }
addEventListener('popstate', (e) => note('top popstate ' + JSON.stringify(e.state)));
const F = () => document.getElementById('f') ? document.getElementById('f').contentWindow : { location: { search: '', hash: 'gone' }, history: { length: 0 } };
const where = () => [location.search + location.hash || '-', history.length, F().location.search + F().location.hash || '-', F().history.length].join(' ');
</script><iframe id=f src=child></iframe><iframe id=x src=http://b.test/child></iframe>";

fn site() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(TOP));
    for url in [format!("{A}/child"), format!("{A}/child?2"), format!("{B}/child"), format!("{B}/child?x2"), format!("{B}/child?p")] {
        h.net.respond("GET", &url, ScriptedResponse::html(CHILD));
    }
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

/// Runs a script in the top document, and gives the state in the call, the state after the tasks, the number of steps
/// for the frame of the other origin, and the events.
fn step(h: &mut Harness, code: &str) -> String {
    let sync = eval(h, &format!("log = []; {code}; return where()"));
    settle(h);
    let after = eval(h, "return where()");
    let x = eval_frame(h, 1, "return here() + '|' + history.length");
    let log = eval(h, "return log.join(' | ')");
    format!("sync {} | after {} {} | {}", sync.trim_matches('"'), after.trim_matches('"'), x.trim_matches('"'), log.trim_matches('"'))
}

#[test]
fn the_frames_and_the_top_document_share_one_list_of_steps() {
    let mut h = site();
    assert_eq!(eval(&mut h, "return where()"), r#""- 1 - 1""#);
    let cases = [
        ("F().location.href = 'child?2'", "sync - 1 - 1 | after - 2 ?2 2 child|2 | child?2 pageshow"),
        ("F().history.pushState(1, '', '?3')", "sync - 3 ?3 3 | after - 3 ?3 3 child|3 | "),
        ("history.pushState(2, '', '?top')", "sync ?top 4 ?3 4 | after ?top 4 ?3 4 child|4 | "),
        ("F().location.hash = 'h'", "sync ?top 5 ?3#h 5 | after ?top 5 ?3#h 5 child|5 | child?3#h popstate null | child?3#h hashchange"),
    ];
    for (code, want) in cases {
        assert_eq!(step(&mut h, code), want, "{code}");
    }
    // The frame of the other origin navigates.
    eval_frame(&mut h, 1, "location.href = 'child?x2'; return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return where()"), r#""?top 6 ?3#h 6""#);
    // `navigation.entries()` stays the list of each frame.
    assert_eq!(eval_frame(&mut h, 1, "return [navigation.entries().length, navigation.currentEntry.index, history.length]"), "[2,1,6]");
    assert_eq!(eval(&mut h, "return [F().navigation.entries().length, F().navigation.currentEntry.index, navigation.entries().length, navigation.currentEntry.index]"), "[4,3,2,1]");
    let cases = [
        // `history.back()` in the top document changes only a frame.
        ("history.back()", "sync ?top 6 ?3#h 6 | after ?top 6 ?3#h 6 child|6 | "),
        ("history.back()", "sync ?top 6 ?3#h 6 | after ?top 6 ?3 6 child|6 | child?3 popstate 1 | child?3 hashchange"),
        // `history.back()` in a frame changes the top document.
        ("F().history.back()", "sync ?top 6 ?3 6 | after - 6 ?3 6 child|6 | top popstate null"),
        ("F().history.back()", "sync - 6 ?3 6 | after - 6 ?2 6 child|6 | child?2 popstate null"),
        ("F().history.forward()", "sync - 6 ?2 6 | after - 6 ?3 6 child|6 | child?3 popstate 1"),
        // One traversal changes three documents.
        ("history.go(3)", "sync - 6 ?3 6 | after ?top 6 ?3#h 6 child?x2|6 | top popstate 2 | child?3#h popstate null | child?3#h hashchange"),
        ("history.go(-10)", "sync ?top 6 ?3#h 6 | after ?top 6 ?3#h 6 child?x2|6 | "),
        ("history.forward()", "sync ?top 6 ?3#h 6 | after ?top 6 ?3#h 6 child?x2|6 | "),
    ];
    for (code, want) in cases {
        assert_eq!(step(&mut h, code), want, "{code}");
    }
    // The first `history.back()` above changed the frame of the other origin: its document came again.
    assert!(h.page.can_go_back() && !h.page.can_go_forward());
    // The host goes back through the same steps.
    h.page.go_back();
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 1, "return here()"), r#""child""#);
    h.page.go_back();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return where()"), r#""?top 6 ?3 6""#);
    h.page.go_forward();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return where()"), r#""?top 6 ?3#h 6""#);
    // A frame that goes away with its element takes its steps away (HTML Standard, "destroy a child navigable").
    // Chrome keeps them: its steps stay, and a traversal to them changes nothing.
    eval(&mut h, "document.getElementById('f').remove(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [history.length, location.search]"), r#"[3,"?top"]"#);
    assert_eq!(eval_frame(&mut h, 0, "return [history.length, here()]"), r#"[3,"child"]"#);
    h.page.go_forward();
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [history.length, here()]"), r#"[3,"child?x2"]"#);
}

/// A new entry of a frame removes the steps after the current step in all frames. The frames of a document that goes
/// away keep their entries in its entry, and a traversal back to the document gives them back (Chrome does the same).
#[test]
fn a_document_that_comes_back_gets_the_entries_of_its_frames() {
    let mut h = site();
    h.net.respond("GET", &format!("{A}/away"), ScriptedResponse::html("<!doctype html><p>away"));
    eval(&mut h, "F().location.href = 'child?2'; return 0");
    settle(&mut h);
    eval(&mut h, "history.back(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return where()"), r#""- 2 - 2""#);
    // A new entry of the frame of the other origin removes the entry `?2` of the other frame.
    eval_frame(&mut h, 1, "history.pushState(null, '', '?p'); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "history.forward(); return where()"), r#""- 2 - 2""#);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return where()"), r#""- 2 - 2""#);
    eval(&mut h, "F().location.href = 'child?2'; return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return where()"), r#""- 3 ?2 3""#);
    // The top document goes away and comes back with the entries of its frames.
    eval(&mut h, "location.href = '/away'; return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.pathname, history.length]"), r#"["/away",4]"#);
    eval(&mut h, "history.go(-2); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.pathname, where()]"), r#"["/","- 4 - 4"]"#);
    assert_eq!(eval_frame(&mut h, 1, "return here()"), r#""child?p""#);
    eval(&mut h, "history.forward(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.pathname, where()]"), r#"["/","- 4 ?2 4"]"#);
    eval(&mut h, "history.forward(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.pathname, history.length]"), r#"["/away",4]"#);
    // A reload shows the frames of the document from the start.
    h.page.go_back();
    settle(&mut h);
    eval(&mut h, "location.reload(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.pathname, where()]"), r#"["/","- 2 - 2"]"#);
}

/// A document that comes back identifies its frames as Chrome 156 does: a frame with a `name` attribute by the name, the
/// other frames by their order. A frame that a script made does not get a session history. The HTML Standard does not
/// say how ("nested history": "This will later contain ways to identify a child navigable across reloads"). Here a
/// script of the second document makes a frame before the frames of the parser.
#[test]
fn a_document_that_comes_back_identifies_its_frames_as_chrome_does() {
    // The lines of Chrome: the element, then the file that its frame shows.
    for (names, want) in [(false, "made=z X=y2 Y=y1"), (true, "made=z X=x1 Y=y2")] {
        let frames = if names { "<iframe id=X name=x src=x1></iframe><iframe id=Y name=y src=y1></iframe>" } else { "<iframe id=X src=x1></iframe><iframe id=Y src=y1></iframe>" };
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{frames}")));
        for name in ["x1", "y1", "y2", "z"] {
            h.net.respond("GET", &format!("{A}/{name}"), ScriptedResponse::html(name));
        }
        h.net.respond("GET", &format!("{A}/away"), ScriptedResponse::html("<!doctype html><p>away"));
        h.page.navigate(&format!("{A}/"));
        settle(&mut h);
        eval(&mut h, "frames[1].location.href = 'y2'; return 0");
        settle(&mut h);
        eval(&mut h, "location.href = '/away'; return 0");
        settle(&mut h);
        let made = "<script>const f = document.createElement('iframe'); f.id = 'made'; f.src = 'z'; document.body.append(f);</script>";
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{made}{frames}")));
        eval(&mut h, "history.back(); return 0");
        settle(&mut h);
        let shown = eval(&mut h, "return [...document.querySelectorAll('iframe')].map((f) => f.id + '=' + f.contentWindow.location.pathname.slice(1)).join(' ')");
        assert_eq!(shown.trim_matches('"'), want, "names: {names}");
    }
}

/// A frame with the `sandbox` attribute changes only its own entries, the entries of its frames, and, with
/// `allow-top-navigation`, the entries of the top document (HTML Standard, "allowed by sandboxing to navigate"; Chrome
/// does the same).
#[test]
fn a_sandboxed_frame_traverses_only_what_its_sandbox_permits() {
    for (allow, top_moves) in [("allow-scripts", false), ("allow-scripts allow-top-navigation", true)] {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><iframe sandbox='{allow}' src=child></iframe><iframe src=child></iframe>")));
        h.net.respond("GET", &format!("{A}/child"), ScriptedResponse::html(CHILD));
        h.net.respond("GET", &format!("{A}/child?s"), ScriptedResponse::html(CHILD));
        h.page.navigate(&format!("{A}/"));
        settle(&mut h);
        eval_frame(&mut h, 0, "location.href = 'child?s'; return 0");
        settle(&mut h);
        eval_frame(&mut h, 0, "location.hash = 's2'; return 0");
        settle(&mut h);
        // Its own entries.
        eval_frame(&mut h, 0, "history.back(); return 0");
        settle(&mut h);
        assert_eq!(eval_frame(&mut h, 0, "return [here(), history.length]"), r#"["child?s",3]"#, "{allow}");
        // The entries of the other frame.
        eval_frame(&mut h, 1, "history.pushState(null, '', '?o'); return 0");
        settle(&mut h);
        eval_frame(&mut h, 0, "history.back(); return 0");
        settle(&mut h);
        assert_eq!(eval_frame(&mut h, 1, "return [here(), history.length]"), r#"["child?o",3]"#, "{allow}");
        // The entries of the top document.
        h.page.go_back();
        settle(&mut h);
        h.page.go_back();
        settle(&mut h);
        eval(&mut h, "history.pushState(null, '', '?t'); return 0");
        settle(&mut h);
        eval_frame(&mut h, 0, "history.back(); return 0");
        settle(&mut h);
        let want = if top_moves { r#""/""# } else { r#""/?t""# };
        assert_eq!(eval(&mut h, "return location.pathname + location.search"), want, "{allow}");
    }
}

/// The steps above `MAX_HISTORY_ENTRIES` go away, the oldest first. The top document keeps its entry: it is the entry
/// of the top frame for each step that stays.
#[test]
fn the_joint_session_history_keeps_50_steps() {
    let mut h = site();
    eval(&mut h, "for (let i = 0; i < 30; i++) F().history.pushState(i, '', '?f' + i); return 0");
    settle(&mut h);
    eval_frame(&mut h, 1, "for (let i = 0; i < 30; i++) history.pushState(i, '', '?x' + i); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [history.length, F().history.length, location.pathname]"), r#"[50,50,"/"]"#);
    assert_eq!(eval_frame(&mut h, 1, "return history.length"), "50");
    eval(&mut h, "history.go(-49); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [where(), location.pathname]"), r#"["- 50 ?f10 50","/"]"#);
    assert_eq!(eval_frame(&mut h, 1, "return here()"), r#""child""#);
}

// ============ The attack tests ============

/// A document of another origin reads `history.length` (the HTML Standard and Chrome permit it), and nothing else of the
/// entries of the other documents: their URLs, their states, and their keys.
#[test]
fn attack_a_frame_of_another_origin_gets_no_entry_of_another_document() {
    let mut h = site();
    eval(&mut h, "history.pushState({ secret: 'top state' }, '', '?secret=1'); F().history.pushState({ secret: 'f state' }, '', '?secret=2'); return 0");
    settle(&mut h);
    let out = eval_frame(&mut h, 1, "return [history.length, history.state, navigation.entries().map((e) => e.url + JSON.stringify(e.getState() ?? null)), navigation.canGoBack, navigation.canGoForward]");
    assert_eq!(out, r#"[3,null,["http://b.test/childnull"],false,false]"#);
    // `history.back()` of the frame of the other origin changes the frame of `a.test`. Its document learns nothing of it.
    eval_frame(&mut h, 1, "log = []; addEventListener('popstate', (e) => log.push('popstate ' + JSON.stringify(e.state))); history.back(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.search, F().location.search, F().history.state]"), r#"["?secret=1","",null]"#);
    assert_eq!(eval_frame(&mut h, 1, "return [log, location.href, document.referrer, history.state, navigation.entries().length]"), r#"[[],"http://b.test/child","http://a.test/",null,1]"#);
    // `navigation.traverseTo` takes only a key of an entry of the frame.
    let key = eval(&mut h, "return navigation.entries()[0].key");
    let out = eval_frame(&mut h, 1, &format!("return navigation.traverseTo({key}).committed.then(() => 'went', (e) => e.name) && 'asked'"));
    assert_eq!(out, r#""asked""#);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.search, history.length]"), r#"["?secret=1",3]"#);
}

/// The top document goes to a document of another origin and back. The URL of its entry gives a document of `b.test`
/// now (a redirect): that document does not get the session histories of the frames of the document of `a.test`.
#[test]
fn attack_the_frames_of_a_document_of_another_origin_get_no_saved_history() {
    let mut h = site();
    eval(&mut h, "F().location.href = 'child?2'; return 0");
    settle(&mut h);
    eval_frame(&mut h, 0, "history.pushState({ secret: 'f state' }, '', '?secret=3'); return 0");
    settle(&mut h);
    h.net.respond("GET", &format!("{A}/away"), ScriptedResponse::html("<!doctype html><p>away"));
    eval(&mut h, "location.href = '/away'; return 0");
    settle(&mut h);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::redirect(302, &format!("{B}/evil")));
    h.net.respond("GET", &format!("{B}/evil"), ScriptedResponse::html(&format!("<!doctype html><iframe src={A}/child></iframe>")));
    eval(&mut h, "history.back(); return 0");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [location.href, history.state]"), r#"["http://b.test/evil",null]"#);
    // The frame shows the URL of its element, not the entry `?secret=3` of the frame of the document of `a.test`.
    assert_eq!(eval_frame(&mut h, 0, "return [location.href, history.state]"), r#"["http://a.test/child",null]"#);
}
