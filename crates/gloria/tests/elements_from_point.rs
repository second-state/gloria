//! `elementsFromPoint` and `elementFromPoint` of a document and of a shadow root (CSSOM View 1, section 5). The
//! results are the ones of Chrome for the same page.

mod common;

use common::{harness, Harness};

const PAGE: &str = r##"<!doctype html><style>html,body{margin:0}div,section{box-sizing:border-box}
#a{position:absolute;left:0;top:0;width:100px;height:100px}
#b{position:absolute;left:10px;top:10px;width:50px;height:50px}
#c{position:absolute;left:20px;top:20px;width:50px;height:50px;pointer-events:none}
#d::before{content:'';position:absolute;left:0;top:100px;width:50px;height:50px}
#clip{position:absolute;left:200px;top:0;width:50px;height:50px;overflow:hidden}#in{width:100px;height:100px}
#tr{position:absolute;left:300px;top:0;width:50px;height:50px;transform:translate(0,100px)}
#host{position:absolute;left:0;top:200px;width:100px;height:100px}
#over{position:absolute;left:200px;top:200px;width:10px;height:20px;font:20px/20px monospace;white-space:pre}
#wrap{position:absolute;left:120px;top:0;width:60px;font:20px/20px monospace}
#vis{position:absolute;left:300px;top:200px;width:50px;height:50px;visibility:hidden}
#svg{position:absolute;left:120px;top:100px;width:100px;height:100px}
</style><body><div id=a><div id=b><div id=c></div></div></div><div id=d></div>
<div id=clip><div id=in></div></div><div id=tr></div>
<div id=host><p id=light style="margin:0">light</p></div><div id=over>mmmmmm</div><div id=wrap><span id=sp>mmm<b id=bb>mmm</b></span></div>
<div id=vis></div>
<svg id=svg viewBox="0 0 100 100"><g id=g><rect id=r1 width=80 height=80 /><rect id=r2 width=50 height=50 fill=red /></g><use id=u href="#r1" /><rect id=r3 width=90 height=90 fill=none /></svg>
<script>
const $id = (id) => document.getElementById(id);
const root = $id('host').attachShadow({ mode: 'open' });
root.innerHTML = '<style>div{width:60px;height:60px}</style><div id=s1><div id=s2></div></div><slot id=sl></slot>';
const n = (l) => l.map((e) => e.id || e.localName).join(',');
const at = (x, y, r = document) => n(r.elementsFromPoint(x, y));
</script>"##;

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn the_list_has_each_element_at_the_point_from_the_top() {
    let mut h = harness(PAGE);
    for (code, want) in [
        // `pointer-events: none` is not in the list.
        ("at(30, 30)", "b,a,html"),
        // A pseudo-element is its element.
        ("at(30, 130)", "d,html"),
        ("at(220, 20) + ' ' + at(270, 20)", "in,clip,html html"),
        ("at(320, 20) + ' ' + at(320, 120)", "html tr,html"),
        ("at(130, 110)", "u,r2,r1,svg,html"),
        ("at(180, 160)", "u,r1,svg,html"),
        ("at(215, 195)", "svg,html"),
        ("at(315, 220)", "html"),
        // The text alone is no element: `elementFromPoint` gives the element of the text.
        ("at(240, 210) + ' ' + document.elementFromPoint(240, 210).id", "html over"),
        ("at(125, 10) + ' ' + at(165, 10)", "sp,wrap,html bb,sp,wrap,html"),
        ("JSON.stringify([document.elementsFromPoint(-1, 5), document.elementsFromPoint(5, 10000)])", "[[],[]]"),
        ("Array.isArray(document.elementsFromPoint(1, 1)) + ' ' + Document.prototype.elementsFromPoint.length", "true 2"),
        ("JSON.stringify(document.implementation.createHTMLDocument('').elementsFromPoint(1, 1))", "[]"),
    ] {
        assert_eq!(js(&mut h, code), want, "{code}");
    }
}

#[test]
fn a_shadow_root_gives_the_elements_that_its_scripts_can_see() {
    let mut h = harness(PAGE);
    for (code, want) in [
        ("at(30, 230) + ' ' + at(30, 230, root)", "host,html s2,s1,host,html"),
        // A slotted element is an element of the document.
        ("at(5, 265) + ' ' + at(5, 265, root)", "light,host,html light,host,html"),
        // The elements around the host, as in Chrome.
        ("at(30, 30, root) + ' ' + root.elementFromPoint(30, 30).id + ' ' + root.elementFromPoint(30, 230).id", "b,a,html b s2"),
        ("JSON.stringify(root.elementsFromPoint(-1, 5))", "[]"),
        ("JSON.stringify(document.createElement('div').attachShadow({ mode: 'open' }).elementsFromPoint(1, 1))", "[]"),
        ("ShadowRoot.prototype.elementsFromPoint.length", "2"),
    ] {
        assert_eq!(js(&mut h, code), want, "{code}");
    }
    // A shadow tree in the shadow tree: the outer root gives the inner host.
    let code = "const inner = root.getElementById('s2').attachShadow({ mode: 'closed' }); inner.innerHTML = '<p id=deep style=\"margin:0;height:20px\"></p>';
        at(5, 205) + ' ' + at(5, 205, root) + ' ' + at(5, 205, inner)";
    assert_eq!(js(&mut h, code), "host,html s2,s1,host,html deep,s2,s1,host,html");
}

#[test]
fn a_slot_with_its_own_text_gives_the_slot() {
    let mut h = harness(PAGE);
    let code = "$id('light').remove(); root.getElementById('sl').textContent = 'fallback';
        const y = 270; at(5, y) + ' ' + at(5, y, root)";
    assert_eq!(js(&mut h, code), "host,html sl,host,html");
}

#[test]
fn the_top_layer_hides_the_inert_elements() {
    let mut h = harness(PAGE);
    let code = "const modal = document.createElement('dialog'); modal.id = 'dl'; modal.style = 'margin:0;padding:0;border:0;width:100px;height:100px';
        document.body.append(modal); modal.showModal(); at(30, 30) + ' ' + at(220, 20)";
    assert_eq!(js(&mut h, code), "dl,html dl,html");
    let code = "modal.close(); const po = document.createElement('div'); po.id = 'po'; po.popover = 'auto';
        po.style = 'margin:0;padding:0;border:0;width:100px;height:100px'; document.body.append(po); po.showPopover(); at(30, 30)";
    assert_eq!(js(&mut h, code), "po,b,a,html");
}

#[test]
fn the_planes_of_a_3d_context_are_in_the_order_of_their_depth() {
    let mut h = harness("<!doctype html><style>body{margin:0}#x{transform-style:preserve-3d;width:100px;height:100px;position:relative}
        #x div{position:absolute;inset:0}</style><div id=x><div id=near style='transform:translateZ(20px)'><div id=leaf></div></div><div id=far style='transform:translateZ(5px)'></div></div>");
    assert_eq!(js(&mut h, "document.elementsFromPoint(50, 50).map((e) => e.id || e.localName).join()"), "leaf,near,far,x,body,html");
}

#[test]
fn a_coordinate_is_a_finite_number() {
    let mut h = harness(PAGE);
    for code in [
        "document.elementsFromPoint(1)",
        "document.elementsFromPoint(NaN, 1)",
        "document.elementFromPoint(1, Infinity)",
        "root.elementFromPoint(1)",
        "root.elementsFromPoint('a', 1)",
        "Document.prototype.elementsFromPoint.call({}, 1, 1)",
        "ShadowRoot.prototype.elementsFromPoint.call(document, 1, 1)",
    ] {
        assert_eq!(js(&mut h, &format!("try {{ {code}; 'no error' }} catch (e) {{ e.name }}")), "TypeError", "{code}");
    }
}

/// The work of a hit test is the work of the script that asks for it.
#[test]
fn the_work_counts_as_steps_of_the_task() {
    let mut h = harness("<!doctype html><style>div{height:1px}</style><body>");
    h.page.set_step_budget(20_000_000);
    js(&mut h, "for (let i = 0; i < 20000; i++) document.body.append(document.createElement('div')); document.elementsFromPoint(1, 1).length");
    for name in ["elementsFromPoint", "elementFromPoint"] {
        let result = h.page.eval(&format!("for (let i = 0; i < 100000; i++) document.{name}(1, 1);"));
        assert!(result.is_err(), "{name}: {result:?}");
    }
}

/// The box of an absolutely positioned pseudo-element is in the box of its containing block. The target is its element:
/// the link of a card that covers the card with its `::after`.
#[test]
fn a_positioned_pseudo_element_is_its_element() {
    let body = "<!doctype html><style>body{margin:0}#card{position:relative;width:100px;height:100px}#link::after{content:'';position:absolute;inset:0}
        #far::before{content:'';position:fixed;left:200px;top:0;width:50px;height:50px}#late{position:absolute;left:0;top:0;width:200px;height:100px;z-index:-1}</style>
        <div id=card><p id=p><a id=link href='#x'>x</a></p></div><div><i id=far></i></div><div id=late></div>";
    let mut h = harness(body);
    let name = "((e) => e.id || e.localName)";
    assert_eq!(js(&mut h, &format!("{name}(document.elementFromPoint(50, 90)) + ' ' + {name}(document.elementFromPoint(220, 20))")), "link far");
    assert_eq!(js(&mut h, &format!("document.elementsFromPoint(50, 90).map({name}).join() + ' ' + document.elementsFromPoint(220, 20).map({name}).join()")), "link,card,body,late,html far,body,html");
    // The root element is below a box with a negative `z-index`.
    assert_eq!(js(&mut h, &format!("document.body.style.height = '20px'; document.elementsFromPoint(150, 90).map({name}).join() + ' ' + {name}(document.elementFromPoint(150, 90))")), "late,html late");
    // The user activates the link with a click at any place of the card.
    h.click(50.0, 90.0);
    h.settle();
    assert_eq!(js(&mut h, "location.hash"), "#x");
    // The pseudo-element of an inert element does not take the point.
    assert_eq!(js(&mut h, &format!("document.getElementById('far').inert = true; document.elementsFromPoint(220, 20).map({name}).join() + ' ' + {name}(document.elementFromPoint(220, 20))")), "body,html body");
}

/// A pointer move tests the point one time if the listeners of its events change nothing that the test reads. If they
/// change the layout, a style, a scroll offset, or the tree, the hover state comes from a second test after them.
#[test]
fn a_pointer_move_tests_the_point_again_only_after_a_change() {
    let body = "<!doctype html><style>body{margin:0}div{width:100px;height:100px}#box{overflow:hidden;height:50px}.tall{height:200px}</style>
        <div id=one></div><div id=two></div><div id=box><div id=in1></div><div id=in2></div></div><div style='height:2000px'></div>
        <script>window.act = null; document.addEventListener('mousemove', () => { if (act) act(); });</script>";
    let mut h = harness(body);
    let hovered = |h: &mut Harness| js(h, "[...document.querySelectorAll(':hover')].map((e) => e.id || e.localName).join()");
    let mut tests = |h: &mut Harness, x: f32, y: f32| {
        let before = gloria::work::hits();
        h.moved(x, y);
        gloria::work::hits() - before
    };
    assert_eq!(tests(&mut h, 50.0, 50.0), 1);
    assert_eq!(hovered(&mut h), "html,body,one");
    assert_eq!(tests(&mut h, 50.0, 150.0), 1);
    assert_eq!(hovered(&mut h), "html,body,two");
    for (act, x, y, want) in [
        // A new layout: `one` grows below the point.
        ("document.getElementById('one').className = 'tall'", 50.0, 120.0, "html,body,one"),
        // A new style without a layout: `one` takes no pointer events.
        ("document.getElementById('one').style.pointerEvents = 'none'", 50.0, 110.0, "html,body"),
        // A scroll offset of an element.
        ("document.getElementById('box').scrollTop = 100", 50.0, 320.0, "html,body,box,in2"),
        // The scroll offset of the viewport.
        ("scrollTo(0, 100)", 50.0, 200.0, "html,body,box,in2"),
        // A change of the tree.
        ("document.getElementById('box').remove()", 50.0, 210.0, "html,body,div"),
    ] {
        js(&mut h, &format!("act = () => {{ act = null; {act} }}"));
        assert_eq!(tests(&mut h, x, y), 2, "{act}");
        assert_eq!(hovered(&mut h), want, "{act}");
    }
}
