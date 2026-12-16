//! `::file-selector-button`: the button of a file control (CSS Pseudo-Elements 4, section 4.4; `docs/browser-design.md`,
//! section 12, "Interaction, forms, and navigation").

mod common;

use common::{harness, Harness, PLAIN};
use gloria::paint::DisplayItem;

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// The texts of the display list with their left edges.
fn texts(h: &Harness) -> Vec<(String, f32)> {
    let items = h.page.display_list().items.iter();
    items.filter_map(|i| if let DisplayItem::Text { text, origin, .. } = i { Some((text.clone(), origin.x)) } else { None }).collect()
}

const FONT: &str = "font: 10px x; box-sizing: border-box";

#[test]
fn a_file_control_has_a_button_and_a_text() {
    let mut h = harness(&format!("{PLAIN}<input type=file id=f style='{FONT}'>"));
    let list = texts(&h);
    assert_eq!(list.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Choose File", "No file chosen"]);
    // The border and the padding of the button are 7 pixels at each side, and its margin is 4 pixels.
    let button = eval(&mut h, "const c = getComputedStyle(f, '::file-selector-button'); [c.display, c.marginRight, c.paddingLeft, c.textAlign, c.boxSizing].join()");
    assert_eq!(button, "inline-block,4px,6px,center,border-box");
    assert_eq!(list[0].1, h.rect("f").x + 7.0);
    let zero = h.rect("f").width / 34.0;
    assert!(zero > 1.0 && zero < 10.0);
    // The button and the text have one baseline.
    let lines: Vec<f32> = h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::Text { origin, .. } = i { Some(origin.y) } else { None }).collect();
    assert_eq!(lines[0], lines[1]);
    // `multiple` changes the label.
    eval(&mut h, "f.multiple = true");
    h.page.pump();
    assert_eq!(texts(&h)[0].0, "Choose Files");
    h.page.check_incremental().unwrap();
}

#[test]
fn the_styles_of_the_button() {
    let mut h = harness(&format!(
        "{PLAIN}<style>input {{ {FONT}; color: rgb(1,2,3) }} .k::file-selector-button {{ border: 0; padding: 5px 20px; margin: 0 0 0 3px; background: rgb(9,8,7) }}
         .none::file-selector-button {{ display: none }} .block::file-selector-button {{ display: block; height: 30px }}</style>
         <input type=file id=f><input type=text id=t class=k>"
    ));
    let plain = texts(&h);
    let gap = |list: &[(String, f32)]| list[1].1 - list[0].1;
    eval(&mut h, "f.className = 'k'");
    h.page.pump();
    h.page.check_incremental().unwrap();
    let styled = texts(&h);
    assert_eq!(styled[0].1, h.rect("f").x + 23.0);
    // Before: 7 pixels at the right and a margin of 4 pixels. Now: 20 pixels.
    assert_eq!(gap(&styled), gap(&plain) - 11.0 + 20.0);
    let read = "const c = getComputedStyle(f, '::file-selector-button'); [c.backgroundColor, c.color, c.paddingTop].join(' ')";
    assert_eq!(eval(&mut h, read), "rgb(9, 8, 7) rgb(1, 2, 3) 5px");
    // Only a file control has the button.
    assert_eq!(texts(&h).len(), 2);
    let height = h.rect("f").height;
    for (class, count) in [("block", 2), ("none", 1), ("", 2)] {
        eval(&mut h, &format!("f.className = '{class}'"));
        h.page.pump();
        h.page.check_incremental().unwrap();
        assert_eq!(texts(&h).len(), count, "{class}");
        if class == "block" {
            assert!(h.rect("f").height > 30.0 && height < 30.0);
        }
    }
    // The type of the control can change.
    eval(&mut h, "f.type = 'text'; t.type = 'file'");
    h.page.pump();
    h.page.check_incremental().unwrap();
    assert_eq!(texts(&h)[0].1, h.rect("t").x + 23.0);
}

#[test]
fn the_selector() {
    let mut h = harness(PLAIN);
    let got = eval(
        &mut h,
        "const s = new CSSStyleSheet(); s.replaceSync('INPUT::FILE-selector-button, a::-webkit-file-upload-button {}');
         ['::file-selector-button', '::-webkit-file-upload-button', '.a:hover::file-selector-button', '::file-selector-button::before', '::target-text', '::highlight(a)', '::file-selector-button:hover'].map((t) => CSS.supports(`selector(${t})`)).join()",
    );
    assert_eq!(got, "true,true,true,false,false,false,false");
    let mut h = harness(&format!("{PLAIN}<style id=s>INPUT::FILE-selector-button {{}}</style>"));
    assert_eq!(eval(&mut h, "s.sheet.cssRules[0].selectorText"), "input::file-selector-button");
}

#[test]
fn a_press_on_the_button_goes_to_the_control() {
    let mut h = harness(&format!("{PLAIN}<input type=file id=f style='{FONT}'><script>var log = []; f.onclick = (e) => log.push(e.target.id)</script>"));
    let r = h.rect("f");
    h.click(r.x + 12.0, r.y + 6.0);
    h.click(r.x + r.width - 3.0, r.y + 6.0);
    assert_eq!(eval(&mut h, "log.join()"), "f,f");
}

#[test]
fn the_button_has_the_zoom_of_its_control() {
    let mut h = harness(&format!(
        "{PLAIN}<style>input {{ {FONT} }} input::file-selector-button {{ width: 60px; padding: 2px 10px; margin: 0 8px 0 0 }} #own::file-selector-button {{ zoom: 2 }}</style>
         <input type=file id=f><br><input type=file id=z style='zoom: 2'><br><div style='zoom: 2'><input type=file id=a></div><input type=file id=own>"
    ));
    let (f, z, a, own) = (h.rect("f"), h.rect("z"), h.rect("a"), h.rect("own"));
    assert_eq!((z.width, z.height), (2.0 * f.width, 2.0 * f.height));
    assert_eq!((a.width, a.height), (2.0 * f.width, 2.0 * f.height));
    // The zoom of the button changes only the button.
    assert_eq!((own.width, own.height), (f.width, 2.0 * f.height));
    // The text after the button: the button has 60 pixels and a margin of 8 pixels. The last text is cut.
    let lefts: Vec<f32> = texts(&h).iter().filter(|t| t.0.starts_with("No ")).map(|t| t.1).collect();
    assert_eq!(lefts, [f.x + 68.0, z.x + 136.0, a.x + 136.0, own.x + 136.0]);
    // The computed lengths have no zoom.
    let read = "['f', 'z', 'a', 'own'].map((i) => { const c = getComputedStyle(document.getElementById(i), '::file-selector-button'); return [c.width, c.paddingLeft, c.marginRight, c.fontSize].join(' ') }).join()";
    assert_eq!(eval(&mut h, read), ["60px 10px 8px 10px"; 4].join(","));
    eval(&mut h, "f.style.zoom = 2");
    h.page.pump();
    h.page.check_incremental().unwrap();
    assert_eq!(h.rect("f").width, z.width);
}
