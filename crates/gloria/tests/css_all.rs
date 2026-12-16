//! The shorthand `all` and the place of the animations in the cascade. The values are those of Chrome
//! (`all.html` and `important-effects.html` of `crates/gloria-ref/tests/chrome` have more of them).

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

#[test]
fn all_is_one_declaration_and_follows_the_changes() {
    let mut h = harness(
        "<style>button { all: unset; color: red } #b { all: initial; width: 20px } #c { color: red; all: inherit !important; color: blue }</style>
        <div style='color: rgb(1, 2, 3)'><button id=a>x</button><p id=b>x</p><p id=c>x</p></div>",
    );
    let get = |h: &mut Harness, id: &str, name: &str| eval(h, &format!("getComputedStyle(document.getElementById('{id}')).{name}"));
    assert_eq!(get(&mut h, "a", "display"), "inline");
    assert_eq!(get(&mut h, "a", "color"), "rgb(255, 0, 0)");
    assert_eq!(get(&mut h, "a", "paddingLeft"), "0px");
    assert_eq!(get(&mut h, "b", "color"), "rgb(0, 0, 0)");
    assert_eq!(get(&mut h, "c", "color"), "rgb(1, 2, 3)");
    eval(&mut h, "document.getElementById('b').style.all = 'revert'");
    assert_eq!(get(&mut h, "b", "display"), "block");
    assert_eq!(get(&mut h, "b", "color"), "rgb(1, 2, 3)");
    h.page.check_incremental().unwrap();
    eval(&mut h, "document.getElementById('b').style.removeProperty('all')");
    assert_eq!(get(&mut h, "b", "display"), "inline");
    h.page.check_incremental().unwrap();
}
