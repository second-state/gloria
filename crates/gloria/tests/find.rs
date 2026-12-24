//! The text search of the host (`Page::find`). The rules of the text come from Chrome 159 (`window.find`).

mod common;

use common::{harness, limit, Harness, PLAIN};
use gloria::find::{FindOptions, FindResult};
use gloria::geom::{Color, Rect};
use gloria::navigate::PageEvent;
use gloria::page::ColorScheme;
use gloria::paint::DisplayItem;

const ACTIVE: Color = Color { r: 0xff, g: 0x96, b: 0x32, a: 255 };
const OTHER: Color = Color { r: 0xff, g: 0xff, b: 0x00, a: 255 };

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn count(html: &str, text: &str, options: FindOptions) -> usize {
    let mut h = harness(&format!("<!DOCTYPE html><body>{html}"));
    let r = h.page.find(text, options);
    assert!(r.complete, "{html}");
    r.matches
}

fn rects(h: &mut Harness, color: Color) -> Vec<Rect> {
    h.settle();
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Rect { rect, color: c, .. } = i { (*c == color).then_some(*rect) } else { None }).collect()
}

fn active(r: FindResult) -> (usize, usize) {
    (r.active.unwrap_or(0), r.matches)
}

#[test]
fn the_text_rules_are_the_rules_of_chrome() {
    let (plain, case, word) = (FindOptions::default(), FindOptions { match_case: true, ..Default::default() }, FindOptions { whole_word: true, ..Default::default() });
    let cases: &[(usize, &str, &str, FindOptions)] = &[
        (1, "<p>résumé</p>", "resume", plain),
        (1, "<p>resume</p>", "résumé", plain),
        (0, "<p>résumé</p>", "resume", case),
        (0, "<p>re\u{301}sume</p>", "re", case),
        (1, "<p>re\u{301}sume</p>", "ré", case),
        (1, "<p>“quoted”</p>", "\"quoted\"", plain),
        (1, "<p>it’s</p>", "it's", plain),
        (1, "<p>a&nbsp;b</p>", "a b", plain),
        (1, "<p>a b</p>", "a\u{a0}b", plain),
        (0, "<p>one</p><p>two</p>", "onetwo", plain),
        (0, "<p>one</p><p>two</p>", "one two", plain),
        (1, "<p>on<b>et</b>wo</p>", "onetwo", plain),
        (0, "<p>one<br>two</p>", "onetwo", plain),
        (0, "<p>one<br>two</p>", "one two", plain),
        (0, "<p>one<img>two</p>", "onetwo", plain),
        (0, "<p>one<span style='float:left'>x</span>two</p>", "onetwo", plain),
        (0, "<p>one<span style='position:absolute'>x</span>two</p>", "onetwo", plain),
        (0, "<p>one<span style='display:inline-block'>two</span></p>", "onetwo", plain),
        (1, "<p>one<span style='visibility:hidden'>x</span>two</p>", "onetwo", plain),
        (0, "<p>one<span style='visibility:hidden'>two</span></p>", "two", plain),
        (1, "<p>one<span style='display:none'>x</span>two</p>", "onetwo", plain),
        (1, "<input value=onetwo>", "onetwo", plain),
        (1, "<input placeholder=onetwo>", "onetwo", plain),
        (0, "<input value=x placeholder=onetwo>", "onetwo", plain),
        (1, "<input type=submit value=onetwo>", "onetwo", plain),
        (0, "<input type=password value=onetwo>", "onetwo", plain),
        (0, "<input type=hidden value=onetwo>", "onetwo", plain),
        (0, "<input type=checkbox value=onetwo>", "onetwo", plain),
        (1, "<button>onetwo</button>", "onetwo", plain),
        (0, "<select><option>onetwo</select>", "onetwo", plain),
        (1, "<select multiple><option>onetwo</select>", "onetwo", plain),
        (0, "<textarea>one\ntwo</textarea>", "one two", plain),
        (1, "<textarea>onetwo</textarea>", "onetwo", plain),
        (1, "<details><summary>s</summary>onetwo</details>", "onetwo", plain),
        (1, "<div hidden=until-found>onetwo</div>", "onetwo", plain),
        (0, "<div hidden>onetwo</div>", "onetwo", plain),
        (0, "<div style='content-visibility:hidden'>onetwo</div>", "onetwo", plain),
        (0, "<ruby>one<rt>x</rt>two<rt>y</rt></ruby>", "onetwo", plain),
        (1, "<ruby>one<rt>xyz</rt></ruby>", "xyz", plain),
        (1, "<p style='text-transform:uppercase'>onetwo</p>", "ONETWO", case),
        (0, "<p style='text-transform:uppercase'>onetwo</p>", "onetwo", case),
        (1, "<p>one&shy;two</p>", "onetwo", plain),
        (1, "<p>one&#x200b;two</p>", "onetwo", plain),
        (1, "<p>one<wbr>two</p>", "onetwo", plain),
        (0, "<pre>one\ntwo</pre>", "one two", plain),
        (0, "<pre>one\ttwo</pre>", "one two", plain),
        (0, "<pre>one  two</pre>", "one two", plain),
        (1, "<p>one  \n two</p>", "one two", plain),
        (0, "<p>one two</p>", "one  two", plain),
        (0, "<div inert>onetwo</div>", "onetwo", plain),
        (1, "<p style='user-select:none'>onetwo</p>", "onetwo", plain),
        (0, "<p>が</p>", "か", plain),
        (1, "<p>ガ</p>", "が", plain),
        (1, "<p>ＡＢ</p>", "ab", plain),
        (1, "<p>Straße</p>", "strasse", plain),
        (1, "<p>ﬁn</p>", "fin", plain),
        (1, "<p>ΟΔΟΣ</p>", "οδος", plain),
        (1, "<p>İ</p>", "i", plain),
        (0, "<p>각</p>", "가", plain),
        (0, "<p>onetwo</p>", "one", word),
        (1, "<p>one two</p>", "one", word),
        (0, "<p>one_two</p>", "one", word),
        (0, "<p>one's</p>", "one", word),
        (1, "<p>one-two</p>", "one", word),
        (1, "<p>中文字</p>", "文", word),
        (0, "<p>one1</p>", "one", word),
        (1, "<p>one.two</p>", "one", word),
        (0, "<table><tr><td>one<td>two</table>", "onetwo", plain),
        (0, "<table><tr><td>one<td>two</table>", "one two", plain),
        (0, "<canvas>onetwo</canvas>", "onetwo", plain),
        (2, "<p>aaaa</p>", "aa", plain),
        (1, "<div style='overflow:hidden;height:0'>onetwo</div>", "onetwo", plain),
        (1, "<div style='opacity:0'>onetwo</div>", "onetwo", plain),
        (1, "<p>one<!-- x -->two</p>", "onetwo", plain),
        (1, "<p>one <b> two</b></p>", "one two", plain),
        (0, "<p>a one </p>", " one ", plain),
        (2, "<p>naïve e\u{301}</p>", "é", plain),
        (1, "<p>שָׁלוֹם</p>", "שלום", plain),
        (1, "<p>مُحَمَّد</p>", "محمد", plain),
        (0, "<p>it`s</p>", "it's", plain),
        (0, "<p>a–b</p>", "a-b", plain),
        (1, "<p>1²</p>", "12", plain),
        (0, "<p>text</p>", "", plain),
        (0, "<p>text</p>", "\u{ad}", plain),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter_map(|(want, html, text, options)| {
            let got = count(html, text, *options);
            (got != *want).then(|| format!("{html} {text:?} {options:?}: {got}, not {want}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_search_goes_forward_and_backward_and_wraps() {
    let mut h = harness(&format!("{PLAIN}<p>x1 x2</p><p>x3</p>"));
    assert_eq!(active(h.page.find("x", FindOptions::default())), (1, 3));
    assert_eq!(active(h.page.find_next(false)), (2, 3));
    assert_eq!(active(h.page.find_next(false)), (3, 3));
    assert_eq!(active(h.page.find_next(false)), (1, 3));
    assert_eq!(active(h.page.find_next(true)), (3, 3));
    // A longer text starts at the active match.
    assert_eq!(active(h.page.find("x3", FindOptions::default())), (1, 1));
    assert_eq!(active(h.page.find("x", FindOptions { backward: true, ..Default::default() })), (3, 3));
    assert_eq!(active(h.page.find("none", FindOptions::default())), (0, 0));
    assert_eq!(active(h.page.find_next(false)), (0, 0));
    h.page.end_find(false);
    assert_eq!(h.page.find_result(), None);
    assert_eq!(active(h.page.find_next(false)), (0, 0));
    // A new search starts at the selection of the user.
    js(&mut h, "getSelection().collapse(document.querySelectorAll('p')[1].firstChild, 0)");
    assert_eq!(active(h.page.find("x", FindOptions::default())), (3, 3));
}

#[test]
fn the_matches_have_colors_and_the_active_match_another() {
    let mut h = harness(&format!("{PLAIN}<p style='margin:0'>ab<b>cd</b>e abcde</p><input id=i value='xabcde'><textarea>q\nabcde</textarea><input type=button value=abcde>"));
    let r = h.page.find("bcd", FindOptions::default());
    assert_eq!(active(r), (1, 5));
    assert_eq!(rects(&mut h, ACTIVE), vec![Rect::new(10.0, 0.0, 10.0, 20.0), Rect::new(20.0, 0.0, 20.0, 20.0)]);
    let others = rects(&mut h, OTHER);
    assert_eq!(others.len(), 4);
    assert_eq!(others[0], Rect::new(70.0, 0.0, 30.0, 20.0));
    assert_eq!(others[1], Rect::new(20.0, 20.0, 30.0, 20.0));
    h.page.find_next(false);
    h.page.find_next(false);
    assert_eq!(rects(&mut h, ACTIVE), vec![Rect::new(20.0, 20.0, 30.0, 20.0)]);
    h.page.end_find(false);
    assert!(rects(&mut h, ACTIVE).is_empty() && rects(&mut h, OTHER).is_empty());
    // The dark look has its own colors, and the text of a match has enough contrast.
    h.page.set_color_scheme(ColorScheme::Dark);
    js(&mut h, "document.documentElement.style.colorScheme = 'dark'");
    h.page.find("bcd", FindOptions::default());
    assert!(rects(&mut h, OTHER).is_empty());
    assert!(!rects(&mut h, Color { r: 0x7a, g: 0x6a, b: 0x00, a: 255 }).is_empty());
}

#[test]
fn the_active_match_scrolls_into_view() {
    let mut h = harness(&format!(
        "{PLAIN}<div style='height:1000px'></div><div id=s style='height:100px;overflow:auto'><div style='height:500px'></div><p>needle</p></div>\
         <div style='height:500px'></div><iframe id=f style='border:0;width:200px;height:100px' srcdoc=\"<style>body{{margin:0}}</style><div style='height:700px'></div>needle\"></iframe><div style='height:900px'></div>"
    ));
    h.page.find("needle", FindOptions::default());
    h.settle();
    let top: f32 = js(&mut h, "document.querySelector('p').getBoundingClientRect().top").parse().unwrap();
    assert!((0.0..300.0).contains(&top), "{top}");
    let inside: f32 = js(&mut h, "document.querySelector('p').getBoundingClientRect().top - s.getBoundingClientRect().top").parse().unwrap();
    assert!((0.0..100.0).contains(&inside), "{inside}");
    assert_eq!(active(h.page.find_next(false)), (2, 2));
    h.settle();
    let top: f32 = js(&mut h, "f.getBoundingClientRect().top + 700 - f.contentWindow.scrollY").parse().unwrap();
    assert!((0.0..300.0).contains(&top), "{top}");
    assert!(js(&mut h, "f.contentWindow.scrollY").parse::<f32>().unwrap() > 500.0);
}

#[test]
fn a_hidden_match_shows_when_it_is_active() {
    let mut h = harness(&format!(
        "{PLAIN}<div id=a hidden=until-found><details id=d><summary>s</summary><p id=p>needle</p></details></div><p>needle</p>\
         <script>window.log = []; for (const t of ['beforematch', 'toggle']) document.addEventListener(t, (e) => log.push([t, e.target.id, e.isTrusted, e.bubbles, e.cancelable, a.hidden]), true)</script>"
    ));
    assert_eq!(js(&mut h, "a.hidden + ' ' + getComputedStyle(a).contentVisibility + ' ' + getComputedStyle(a).display"), "until-found hidden block");
    h.page.find("needle", FindOptions { backward: true, ..Default::default() });
    h.settle();
    assert_eq!(js(&mut h, "a.hidden + ' ' + d.open + ' ' + log.length"), "until-found false 0");
    let r = h.page.find_next(false);
    assert_eq!(active(r), (1, 2));
    h.settle();
    assert_eq!(js(&mut h, "a.hidden + ' ' + d.open + ' ' + JSON.stringify(log[0])"), "false true [\"beforematch\",\"a\",true,true,false,\"until-found\"]");
    assert_eq!(rects(&mut h, ACTIVE).len(), 1);
    // The attribute from a script.
    assert_eq!(js(&mut h, "a.hidden = 'UNTIL-FOUND'; a.getAttribute('hidden') + a.hidden"), "until-founduntil-found");
    assert_eq!(js(&mut h, "a.hidden = true; a.getAttribute('hidden') + a.hidden; "), "true");
    assert_eq!(js(&mut h, "a.hidden = 0; String(a.getAttribute('hidden')) + a.hidden"), "nullfalse");
}

#[test]
fn a_listener_of_beforematch_can_do_anything() {
    for action in ["a.remove()", "a.hidden = 'until-found'; document.body.append(a.cloneNode(true))", "document.body.innerHTML = ''", "location.href = 'about:blank'", "document.open(); document.write('x'); document.close()", "throw 1"] {
        let mut h = harness(&format!("{PLAIN}<div id=a hidden=until-found>needle</div><script>a.addEventListener('beforematch', () => {{ {action} }})</script>"));
        h.page.find("needle", FindOptions::default());
        h.settle();
        h.page.find_next(false);
        h.settle();
    }
}

#[test]
fn the_search_follows_the_changes_of_the_page() {
    let mut h = harness(&format!("{PLAIN}<p id=a>needle</p><p id=b>needle</p><input id=i>"));
    h.page.find("needle", FindOptions::default());
    h.page.find_next(false);
    h.page.take_events();
    js(&mut h, "a.before('needle ')");
    h.settle();
    let found = |h: &mut Harness| h.page.take_events().into_iter().filter_map(|e| if let PageEvent::FindUpdated(r) = e { Some(active(r)) } else { None }).collect::<Vec<_>>();
    assert_eq!(found(&mut h), [(3, 3)]);
    js(&mut h, "i.value = 'needle'");
    h.settle();
    assert_eq!(found(&mut h), [(3, 4)]);
    js(&mut h, "b.remove()");
    h.settle();
    assert_eq!(found(&mut h), [(3, 3)]);
    h.settle();
    assert!(found(&mut h).is_empty());
    h.page.load_html("<p>needle", "http://portal.test/2");
    h.settle();
    assert_eq!(h.page.find_result(), None);
}

#[test]
fn a_script_does_not_see_the_search() {
    let mut h = harness(&format!(
        "{PLAIN}<p id=p>a needle</p><iframe id=f src='http://other.test/'></iframe><script>window.log = []; for (const t of ['selectionchange', 'focus', 'blur', 'select', 'beforematch']) document.addEventListener(t, () => log.push(t), true); p.setAttribute('x', 1)</script>"
    ));
    let id = h.net.requests().iter().find(|r| r.url == "http://other.test/").map(|r| r.url.clone());
    assert!(id.is_some());
    let before = js(&mut h, "document.documentElement.outerHTML + getSelection().rangeCount + CSS.highlights.size + getComputedStyle(p).color");
    h.page.find("needle", FindOptions::default());
    h.settle();
    assert_eq!(js(&mut h, "document.documentElement.outerHTML + getSelection().rangeCount + CSS.highlights.size + getComputedStyle(p).color"), before);
    assert_eq!(js(&mut h, "log.length"), "0");
    // The end of the search can select the active match, as Chrome does.
    h.page.end_find(true);
    h.settle();
    assert_eq!(js(&mut h, "getSelection().toString() + log"), "needleselectionchange");
}

#[test]
fn a_frame_of_another_origin_counts_for_the_host_only() {
    let mut h = common::empty();
    h.net.respond("GET", "http://other.test/", gloria::host::ScriptedResponse::html("<body>secret<script>onscroll = () => 0</script>"));
    h.page.load_html("<p>secret</p><iframe src='http://other.test/'></iframe><iframe sandbox srcdoc='secret'></iframe>", "http://portal.test/");
    h.settle();
    assert_eq!(active(h.page.find("secret", FindOptions::default())), (1, 3));
    assert_eq!(active(h.page.find_next(true)), (3, 3));
    assert_eq!(active(h.page.find_next(true)), (2, 3));
    h.settle();
    assert_eq!(rects(&mut h, ACTIVE).len(), 1);
}

#[test]
fn a_shadow_tree_gives_its_text_in_the_flat_order() {
    let mut h = harness("<div id=d><b slot=x>B</b>rest</div><script>d.attachShadow({mode: 'closed'}).innerHTML = 'A<slot name=x></slot>C'</script>");
    assert_eq!(h.page.find("abc", FindOptions::default()).matches, 1);
    assert_eq!(h.page.find("rest", FindOptions::default()).matches, 0);
}

#[test]
fn a_large_document_takes_more_calls_and_limits() {
    let mut h = harness(&format!("{PLAIN}<pre id=p></pre>"));
    // A layout pass for this document is above the default layout limit, and a document above the limit has no styles
    // and no text for the search.
    h.page.set_layout_limit(1 << 30);
    js(&mut h, "p.textContent = 'lorem ipsum dolor\\n'.repeat(300000) + 'needle'; p.style.display = 'contents'");
    let start = std::time::Instant::now();
    let r = h.page.find("needle", FindOptions::default());
    assert!(!r.complete, "{r:?}");
    assert!(start.elapsed() < limit(20));
    let mut calls = 0;
    while !h.page.find_result().unwrap().complete {
        let next = h.page.pump().next_timer;
        assert!(next.is_some() || h.page.find_result().unwrap().complete);
        calls += 1;
        assert!(calls < 50);
    }
    assert_eq!(active(h.page.find_result().unwrap()), (1, 1));
    // The number of matches has a limit.
    let r = h.page.find("o", FindOptions::default());
    for _ in 0..10 {
        h.page.pump();
    }
    let r2 = h.page.find_result().unwrap();
    assert!(r2.limited && r2.complete && r2.matches >= r.matches && r2.matches <= 100_000, "{r2:?}");
    // A text with a bad case for the search.
    js(&mut h, "p.textContent = 'a'.repeat(3000000)");
    h.settle();
    let start = std::time::Instant::now();
    h.page.find(&"a".repeat(4000), FindOptions { whole_word: true, ..Default::default() });
    for _ in 0..5 {
        h.page.pump();
    }
    assert!(start.elapsed() < limit(30));
}
