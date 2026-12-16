//! Masks (CSS Masking 1, section 7) and `image-set()` (CSS Images 4, section 2.5). The texts and the places are the
//! ones of Chrome.

mod common;

use common::{harness, Harness, PLAIN};
use gloria::geom::Rect;
use gloria::paint::{DisplayItem, GroupMask, MaskComposite};

fn page(html: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{html}"))
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn masks(h: &Harness) -> Vec<GroupMask> {
    h.page.display_list().items.iter().filter_map(|i| if let DisplayItem::PushEffect { mask: Some(m), .. } = i { Some((**m).clone()) } else { None }).collect()
}

/// The rectangles of the gradients of each layer, from the bottom to the top.
fn rects(mask: &GroupMask) -> Vec<Vec<(f32, f32, f32, f32)>> {
    let one = |i: &DisplayItem| if let DisplayItem::Gradient { rect, .. } = i { Some((rect.x, rect.y, rect.width, rect.height)) } else { None };
    mask.layers.iter().map(|l| l.items.iter().filter_map(one).collect()).collect()
}

const G: &str = "linear-gradient(red, blue)";

#[test]
fn the_mask_properties_have_the_texts_of_the_standard() {
    let mut h = page("<div id=e></div>");
    let g = "linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255))";
    for (name, value, computed) in [
        ("mask-mode", "luminance, match-source", "luminance, match-source"),
        ("mask-mode", "none", "match-source"),
        ("mask-composite", "subtract, exclude", "subtract, exclude"),
        ("-webkit-mask-composite", "source-in", "intersect"),
        ("mask-clip", "content-box, no-clip", "content-box, no-clip"),
        ("-webkit-mask-clip", "padding-box", "padding-box"),
        ("mask-origin", "padding-box", "padding-box"),
        ("mask-origin", "fill-box", "content-box"),
    ] {
        // A list has at most the number of the layers of `mask-image`.
        let images = vec!["none"; value.split(',').count()].join(", ");
        let code = format!("e.style.cssText = 'mask-image: {images}'; e.style.setProperty('{name}', '{value}'); getComputedStyle(e).getPropertyValue('{name}')");
        assert_eq!(js(&mut h, &code), computed, "{name}: {value}");
    }
    for (value, text) in [
        ("none".to_string(), "none".to_string()),
        (format!("{G} 0% 0% / auto repeat border-box border-box add match-source"), g.to_string()),
        (format!("{G} content-box exclude, {G}"), format!("{g} content-box exclude, {g}")),
        (format!("{G} luminance"), format!("{g} luminance")),
        (format!("{G} padding-box content-box"), format!("{g} padding-box content-box")),
        (format!("{G} no-clip"), format!("{g} no-clip")),
        (format!("{G} content-box no-clip"), format!("{g} content-box no-clip")),
    ] {
        assert_eq!(js(&mut h, &format!("e.style.mask = '{value}'; getComputedStyle(e).mask")), text, "{value}");
    }
}

#[test]
fn a_mask_is_a_part_of_the_group_of_the_box() {
    let h = page(&format!(
        "<div id=a style='position:relative;width:60px;height:40px;border:10px solid;padding:10px;opacity:0.5;mask:{G} padding-box content-box intersect, {G} luminance'><p id=in>text</p></div>"
    ));
    let a = h.rect("a");
    let [mask] = &masks(&h)[..] else { panic!("one mask") };
    // The order is from the bottom to the top. The gradient covers the origin box, and the clip cuts it.
    assert_eq!((mask.layers[0].luminance, mask.layers[1].luminance, mask.layers[1].composite), (true, false, MaskComposite::Intersect));
    assert_eq!(rects(mask)[0], [(a.x, a.y, 100.0, 80.0)]);
    assert_eq!(rects(mask)[1], [(a.x + 20.0, a.y + 20.0, 60.0, 40.0)]);
    // The group has the opacity and the text of the box.
    let items = &h.page.display_list().items;
    let start = items.iter().position(|i| matches!(i, DisplayItem::PushEffect { opacity, .. } if *opacity == 0.5)).expect("the group");
    let end = items.iter().position(|i| matches!(i, DisplayItem::PopEffect)).expect("the end of the group");
    assert!(items[start..end].iter().any(|i| matches!(i, DisplayItem::Text { .. })));
}

#[test]
fn a_mask_without_a_picture_hides_the_box() {
    // Chrome: a layer `none` is not there, and an image that failed covers nothing.
    for (mask, shows, layers) in [
        ("none".to_string(), true, 0),
        (format!("none intersect, {G}"), true, 1),
        ("url(/none.png)".to_string(), false, 0),
        (format!("url(/none.png), {G}"), true, 2),
        // A layer that names an element that is not there is transparent.
        ("url(#m)".to_string(), false, 0),
        (format!("url(#m), {G}"), true, 2),
    ] {
        let mut h = page(&format!("<div id=a style='width:10px;height:10px;background:lime;mask:{mask}'><b>x</b></div>"));
        h.settle();
        let items = &h.page.display_list().items;
        let found = items.iter().any(|i| matches!(i, DisplayItem::Rect { color, .. } if color.g == 255 && color.r == 0));
        assert_eq!((found, masks(&h).first().map_or(0, |m| m.layers.len())), (shows, layers), "{mask}");
        // A mask has no effect on the hit test.
        let r = h.rect("a");
        assert!(h.page.hit_test(r.x + 5.0, r.y + 5.0).is_some());
        h.page.check_incremental().expect("the incremental update");
    }
}

#[test]
fn a_mask_makes_a_stacking_context_and_its_tiles_have_a_limit() {
    let mut h = page(&format!("<div id=a style='position:relative;width:900px;height:900px;background:red;mask:{G} 0 0 / 1px 1px, {G} 0 0 / 1px 1px'><b id=b style='position:absolute;z-index:-1'>x</b></div>"));
    let mask = masks(&h).remove(0);
    assert!(mask.layers.iter().all(|l| l.items.len() <= 4098), "{:?}", mask.layers.iter().map(|l| l.items.len()).collect::<Vec<_>>());
    // The negative box is above the background of the stacking context.
    let items = &h.page.display_list().items;
    let push = items.iter().position(|i| matches!(i, DisplayItem::PushEffect { .. })).unwrap();
    let text = items.iter().position(|i| matches!(i, DisplayItem::Text { .. }));
    assert!(text.is_some_and(|t| t > push));
    h.page.check_incremental().expect("the incremental update");
    assert_eq!(js(&mut h, "a.style.mask = 'none'; getComputedStyle(a).maskImage"), "none");
    h.settle();
    assert!(masks(&h).is_empty());
}

#[test]
fn image_set_selects_the_image_of_the_device() {
    let mut h = page("<div id=e></div>");
    for (value, computed) in [
        ("image-set(\"a.png\" 1x, \"b.png\" 2x)", "image-set(url(\"http://portal.test/a.png\") 1dppx, url(\"http://portal.test/b.png\") 2dppx)"),
        ("-webkit-image-set(url(a.png) 96dpi)", "image-set(url(\"http://portal.test/a.png\") 1dppx)"),
        ("image-set(url(a.png) type(\"image/png\") 2dppx)", "image-set(url(\"http://portal.test/a.png\") 2dppx type(\"image/png\"))"),
        ("image-set(linear-gradient(red, blue))", "image-set(linear-gradient(rgb(255, 0, 0), rgb(0, 0, 255)) 1dppx)"),
        ("image-set(none 1x)", "none"),
        ("image-set(image-set(url(a.png)))", "none"),
        ("image-set(url(a.png) -1x)", "none"),
    ] {
        let code = format!("e.style.backgroundImage = ''; e.style.backgroundImage = '{value}'; getComputedStyle(e).backgroundImage");
        assert_eq!(js(&mut h, &code), computed, "{value}");
    }
    // The page loads only the image that it shows: the smallest density that is not less than the one of the device.
    for (set, asked) in [
        ("url(/3x.png) 3x, url(/1x.png) 1x, url(/2x.png) 2x", "/1x.png"),
        ("url(/half.png) 0.5x, url(/quarter.png) 0.25x", "/half.png"),
        ("url(/no.avif) type(\"image/avif\") 1x, url(/yes.png) type(\"image/png\") 1x", "/yes.png"),
        ("url(/3x.png) 3x, url(/2x.png) 2x", "/2x.png"),
    ] {
        let mut h = page(&format!("<div style='width:10px;height:10px;background-image:image-set({})'></div>", set.replace('"', "&quot;")));
        h.settle();
        let urls: Vec<String> = h.net.requests().iter().map(|r| r.url.clone()).filter(|u| u.contains(".png") || u.contains(".avif")).collect();
        assert_eq!(urls.len(), 1, "{set}: {urls:?}");
        assert!(urls[0].ends_with(asked), "{set}: {urls:?}");
    }
}

#[test]
fn the_density_of_image_set_gives_the_natural_size() {
    // A drawing has no size in pixels that the density could divide: a gradient fills the box.
    let h = page(&format!("<div id=a style='width:40px;height:20px;background:image-set({G} 2x) no-repeat'></div>"));
    let a = h.rect("a");
    let rect = h.page.display_list().items.iter().find_map(|i| if let DisplayItem::Gradient { rect, .. } = i { Some(*rect) } else { None });
    assert_eq!(rect, Some(Rect::new(a.x, a.y, 40.0, 20.0)));
}

#[test]
fn the_colors_of_a_mask_follow_the_color_scheme() {
    let g = "linear-gradient(light-dark(red, transparent), lime)";
    for (scheme, color) in [("light", "rgb(255, 0, 0)"), ("dark", "rgba(0, 0, 0, 0)")] {
        for (value, text) in [
            (g.to_string(), format!("linear-gradient({color}, rgb(0, 255, 0))")),
            (format!("image-set({g} 1x)"), format!("image-set(linear-gradient({color}, rgb(0, 255, 0)) 1dppx)")),
        ] {
            let mut h = page(&format!("<div id=e style='color-scheme:{scheme};width:40px;height:20px;background:red;mask-image:{value}'>x</div>"));
            assert_eq!(js(&mut h, "getComputedStyle(e).maskImage"), text, "{scheme}");
            assert_eq!(rects(&masks(&h)[0]), [[(0.0, 0.0, 40.0, 20.0)]], "{scheme} {value}");
        }
    }
}

#[test]
fn a_mask_contains_the_decorations_of_the_text() {
    let h = page(&format!("<p style='margin:0;width:100px;mask-image:{G};text-decoration:underline wavy red'>text</p><u>x</u>"));
    let items = &h.page.display_list().items;
    let at = |f: &dyn Fn(&DisplayItem) -> bool| items.iter().position(f);
    let push = at(&|i| matches!(i, DisplayItem::PushEffect { mask: Some(_), .. })).unwrap();
    let pop = at(&|i| matches!(i, DisplayItem::PopEffect)).unwrap();
    let inside = items[push + 1..pop].iter().filter(|i| !matches!(i, DisplayItem::Text { .. })).count();
    assert!(inside > 0, "the line is in the group");
}
