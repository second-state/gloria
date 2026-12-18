//! The descendants of an element with `display: none` have no style slot: the cascade does not compute their styles
//! (`css::cascade`, `Cx::clear`), as in Blink and WebKit. A reader for a script computes such a style when it asks
//! (`page::Core::style_of`), and the other readers take an element without a style as an element without a box.
//!
//! The expected values come from Chrome (`--headless --dump-dom` of the same pages).

mod common;

use common::Harness;

/// Many elements in an element with `display: none`.
fn hidden(n: usize) -> String {
    format!("<div id=h style='display: none; font-size: 40px; color: rgb(0, 128, 0)'>{}</div>", "<p>x <span>y</span></p>".repeat(n))
}

fn page(body: &str) -> Harness {
    let mut h = common::harness(&format!("<!DOCTYPE html><style>.big {{ font-size: 2em }}</style><main><p id=a>a</p></main>{body}"));
    h.settle();
    if let Err(e) = h.page.check_incremental() {
        panic!("the load: {e}");
    }
    h
}

/// The styles that the cascade computes for a load of `body`.
fn styles_of_load(body: &str) -> u64 {
    let before = gloria::work::styles();
    page(body);
    gloria::work::styles() - before
}

/// Runs a script, and returns the number of styles that the cascade computed for it and for the update after it.
fn change(h: &mut Harness, script: &str) -> u64 {
    h.settle();
    let before = gloria::work::styles();
    h.page.eval(&format!("{{ {script} }}")).unwrap();
    h.settle();
    let made = gloria::work::styles() - before;
    if let Err(e) = h.page.check_incremental() {
        panic!("after {script}: {e}");
    }
    made
}

fn eval(h: &mut Harness, script: &str) -> String {
    h.page.eval(script).unwrap()
}

#[test]
fn the_cascade_does_not_compute_the_styles_of_the_descendants() {
    let few = styles_of_load(&hidden(1));
    let many = styles_of_load(&hidden(1000));
    assert_eq!(few, many, "the 2998 hidden elements more must not get a style");
    // A change of the root gives a new style to each element with a style, and to no hidden element.
    let mut h = page(&hidden(1000));
    let made = change(&mut h, "document.documentElement.style.fontSize = '20px'");
    assert!(made < 10, "{made} styles");
}

#[test]
fn a_script_reads_the_style_of_a_hidden_element() {
    let mut h = page(&format!("{}<div style='display: none'><b id=b class=big>b</b></div>", hidden(10)));
    let before = gloria::work::styles();
    // The style inherits from the element with `display: none`, and the rules match.
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('#h span')).color"), "rgb(0, 128, 0)");
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('#h span')).fontSize"), "40px");
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('b')).fontSize"), "32px");
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('#h span')).display"), "inline");
    // The read does not put a style into a slot.
    assert_eq!(gloria::work::styles(), before);
    // A change of a style that the hidden element inherits gives a new answer.
    h.page.eval("document.getElementById('h').style.fontSize = '10px'").unwrap();
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('#h span')).fontSize"), "10px");
    // A change of a rule too.
    h.page.eval("document.styleSheets[0].insertRule('#b { font-size: 7px }', 1)").unwrap();
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('b')).fontSize"), "7px");
}

#[test]
fn an_element_that_shows_again_gets_its_styles() {
    let mut h = page(&hidden(100));
    let made = change(&mut h, "document.getElementById('h').style.display = 'block'");
    // The 100 paragraphs, their 100 `span` elements, and the element.
    assert!(made > 200, "{made} styles");
    assert!(h.rect("h").height > 0.0);
    let made = change(&mut h, "document.getElementById('h').style.display = 'none'");
    assert!(made < 10, "{made} styles");
    // The styles of a subtree whose root gets `display: none` from a class of an ancestor.
    change(&mut h, "document.styleSheets[0].insertRule('.x #h { display: none !important }', 0); document.getElementById('h').style.display = 'block'");
    let made = change(&mut h, "document.body.classList.add('x')");
    assert!(made < 10, "{made} styles");
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('#h span')).fontSize"), "40px");
    let made = change(&mut h, "document.body.classList.remove('x')");
    assert!(made > 200, "{made} styles");
}

#[test]
fn the_inner_text_of_a_hidden_element_is_its_text_content() {
    let mut h = page("<div style='display: none'><p id=p>a<b>b</b></p></div><p id=q style='display: none'>c<br>d</p>");
    assert_eq!(eval(&mut h, "document.getElementById('p').innerText"), "ab");
    assert_eq!(eval(&mut h, "document.getElementById('q').innerText"), "cd");
}

#[test]
fn a_hidden_element_is_not_focusable() {
    let mut h = page("<div style='display: none'><button id=b>x</button><input id=i></div>");
    assert_eq!(eval(&mut h, "document.getElementById('b').focus(); document.getElementById('i').focus(); document.activeElement.tagName"), "BODY");
}

#[test]
fn the_font_of_a_hidden_canvas_comes_from_its_style() {
    let mut h = page("<div style='display: none; font-size: 40px'><canvas id=c></canvas></div>");
    assert_eq!(eval(&mut h, "var c = document.getElementById('c').getContext('2d'); c.font = '2em serif'; c.font"), "80px serif");
}

#[test]
fn a_hidden_element_has_no_animations() {
    let mut h = page(
        "<style>@keyframes k { from { opacity: 0.5 } to { opacity: 1 } } #an { animation: k 10s }
         #t { transition: opacity 10s; opacity: 1 } @starting-style { #t { opacity: 0 } }</style>
         <div id=d style='display: none'><p id=an>a</p><p id=t>t</p></div>",
    );
    assert_eq!(eval(&mut h, "document.getAnimations().length"), "0");
    // An element that gets a box starts its animation, and its transition from its starting style.
    h.page.eval("document.getElementById('d').style.display = 'block'").unwrap();
    assert_eq!(eval(&mut h, "document.getAnimations().map(a => a.constructor.name).sort().join()"), "CSSAnimation,CSSTransition");
    h.page.eval("document.getElementById('d').style.display = 'none'").unwrap();
    assert_eq!(eval(&mut h, "document.getAnimations().length"), "0");
}



#[test]
fn a_hidden_element_has_the_effects_of_the_animations_of_scripts() {
    let mut h = page("<style>#t { color: rgb(0, 0, 255) }</style><div id=d style='display: none'><p id=an>a<span id=s>s</span></p></div><p id=x style='display: none'>x<b id=y>y</b></p>");
    let color = |h: &mut Harness, id: &str| eval(h, &format!("getComputedStyle(document.getElementById('{id}')).color"));
    // An element in an element with `display: none`, and its child.
    h.page.eval("document.getElementById('an').animate({ color: ['rgb(255, 0, 0)', 'rgb(255, 0, 0)'] }, 100000)").unwrap();
    assert_eq!(color(&mut h, "an"), "rgb(255, 0, 0)");
    assert_eq!(color(&mut h, "s"), "rgb(255, 0, 0)");
    h.settle();
    assert_eq!(color(&mut h, "s"), "rgb(255, 0, 0)");
    // An element with `display: none`, and its child.
    assert_eq!(color(&mut h, "x"), "rgb(0, 0, 0)");
    h.page.eval("document.getElementById('x').animate({ color: ['rgb(0, 0, 0)', 'rgb(200, 0, 0)'] }, { duration: 1000, fill: 'both' })").unwrap();
    h.settle();
    assert_eq!(color(&mut h, "x"), "rgb(0, 0, 0)");
    h.clock.advance(500.0);
    h.settle();
    assert_eq!(color(&mut h, "x"), "rgb(100, 0, 0)");
    assert_eq!(color(&mut h, "y"), "rgb(100, 0, 0)");
    h.clock.advance(1000.0);
    h.settle();
    assert_eq!(color(&mut h, "y"), "rgb(200, 0, 0)");
    // The cascade puts no effect into a slot.
    if let Err(e) = h.page.check_incremental() {
        panic!("{e}");
    }
}
