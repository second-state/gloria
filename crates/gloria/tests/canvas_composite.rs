//! `globalCompositeOperation`: each operation against the formulas of the Compositing and Blending specification.
//! The test has its own copy of the formulas.

mod common;

use common::{harness, Harness, PLAIN};

type Rgb = [f64; 3];

const PORTER_DUFF: [&str; 11] = ["source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out", "destination-atop", "lighter", "copy", "xor"];
const BLEND: [&str; 15] = ["multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity"];

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn numbers(text: &str) -> Vec<f64> {
    text.trim_matches(['[', ']']).split(',').map(|v| v.parse().unwrap()).collect()
}

fn lum(c: Rgb) -> f64 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn clip_color(c: Rgb) -> Rgb {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut c = c;
    if n < 0.0 {
        c = c.map(|v| l + (v - l) * l / (l - n));
    }
    if x > 1.0 {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l));
    }
    c
}

fn set_lum(c: Rgb, l: f64) -> Rgb {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}

fn sat(c: Rgb) -> f64 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: Rgb, s: f64) -> Rgb {
    let mut order = [0, 1, 2];
    order.sort_by(|a, b| c[*a].partial_cmp(&c[*b]).unwrap());
    let [min, mid, max] = order;
    let mut out = [0.0; 3];
    if c[max] > c[min] {
        out[mid] = (c[mid] - c[min]) * s / (c[max] - c[min]);
        out[max] = s;
    }
    out
}

/// The blend function B(backdrop, source) of a blend mode.
fn blend(mode: &str, cb: Rgb, cs: Rgb) -> Rgb {
    let each = |f: &dyn Fn(f64, f64) -> f64| [f(cb[0], cs[0]), f(cb[1], cs[1]), f(cb[2], cs[2])];
    let multiply = |b: f64, s: f64| b * s;
    let screen = |b: f64, s: f64| b + s - b * s;
    let hard_light = |b: f64, s: f64| if s <= 0.5 { multiply(b, 2.0 * s) } else { screen(b, 2.0 * s - 1.0) };
    match mode {
        "multiply" => each(&multiply),
        "screen" => each(&screen),
        "overlay" => each(&|b, s| hard_light(s, b)),
        "darken" => each(&|b, s| b.min(s)),
        "lighten" => each(&|b, s| b.max(s)),
        "color-dodge" => each(&|b, s| if b == 0.0 { 0.0 } else if s == 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) }),
        "color-burn" => each(&|b, s| if b == 1.0 { 1.0 } else if s == 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) }),
        "hard-light" => each(&hard_light),
        "soft-light" => each(&|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        "difference" => each(&|b, s| (b - s).abs()),
        "exclusion" => each(&|b, s| b + s - 2.0 * b * s),
        "hue" => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        "saturation" => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        "color" => set_lum(cs, lum(cb)),
        "luminosity" => set_lum(cb, lum(cs)),
        _ => panic!("{mode}"),
    }
}

/// The result of an operation for a source and a backdrop: colors without premultiplied alpha, 0 to 1.
fn expected(op: &str, cs: Rgb, a_s: f64, cb: Rgb, a_b: f64) -> [f64; 4] {
    let (fa, fb, source) = match op {
        "source-over" => (1.0, 1.0 - a_s, cs),
        "source-in" => (a_b, 0.0, cs),
        "source-out" => (1.0 - a_b, 0.0, cs),
        "source-atop" => (a_b, 1.0 - a_s, cs),
        "destination-over" => (1.0 - a_b, 1.0, cs),
        "destination-in" => (0.0, a_s, cs),
        "destination-out" => (0.0, 1.0 - a_s, cs),
        "destination-atop" => (1.0 - a_b, a_s, cs),
        "lighter" => (1.0, 1.0, cs),
        "copy" => (1.0, 0.0, cs),
        "xor" => (1.0 - a_b, 1.0 - a_s, cs),
        mode => {
            // A blend mode: the source color mixes with the blend result by the alpha of the backdrop. Then source-over.
            let b = blend(mode, cb, cs);
            (1.0, 1.0 - a_s, [0, 1, 2].map(|i| (1.0 - a_b) * cs[i] + a_b * b[i]))
        }
    };
    let alpha = (a_s * fa + a_b * fb).min(1.0);
    let mut out = [0.0, 0.0, 0.0, alpha];
    if alpha > 0.0 {
        for i in 0..3 {
            out[i] = ((a_s * fa * source[i] + a_b * fb * cb[i]) / alpha).min(1.0);
        }
    }
    out
}

const BACKDROP: [u8; 3] = [40, 80, 200];
const SOURCE: [u8; 3] = [220, 120, 30];

/// Fills the canvas with the backdrop, then draws a rectangle with the source and the operation. Returns the
/// pixel in the rectangle and a pixel outside of it.
fn run(h: &mut Harness, op: &str, alpha_s: u8, alpha_b: u8) -> (Vec<f64>, Vec<f64>) {
    let color = |c: [u8; 3], a: u8| format!("rgba({}, {}, {}, {})", c[0], c[1], c[2], a as f64 / 255.0);
    let got = eval(
        h,
        &format!(
            "c.width = 8; x.fillStyle = '{}'; x.fillRect(0, 0, 8, 8); x.globalCompositeOperation = '{op}'; x.fillStyle = '{}'; x.fillRect(0, 0, 4, 4); return [...x.getImageData(1, 1, 1, 1).data, ...x.getImageData(6, 6, 1, 1).data]",
            color(BACKDROP, alpha_b),
            color(SOURCE, alpha_s)
        ),
    );
    let all = numbers(&got);
    (all[..4].to_vec(), all[4..].to_vec())
}

fn check(op: &str, got: &[f64], want: [f64; 4], what: &str) {
    let want = want.map(|v| v * 255.0);
    // A pixel with a small alpha has colors with a large error: the bitmap has 8 bits without premultiplied alpha.
    let slack = if want[3] < 1.0 { 0.0 } else { 2.0 + 255.0 / want[3] };
    assert!((got[3] - want[3]).abs() <= 2.0, "{op} {what}: alpha {got:?} {want:?}");
    if want[3] >= 1.0 {
        for i in 0..3 {
            assert!((got[i] - want[i]).abs() <= slack, "{op} {what}: channel {i} {got:?} {want:?}");
        }
    }
}

#[test]
fn each_operation_has_the_result_of_its_formula() {
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=8 height=8></canvas><script>var c = document.getElementById('c'), x = c.getContext('2d');</script>"));
    let unit = |c: [u8; 3]| c.map(|v| v as f64 / 255.0);
    for op in PORTER_DUFF.iter().chain(&BLEND) {
        assert_eq!(eval(&mut h, &format!("x.globalCompositeOperation = '{op}'; return x.globalCompositeOperation")), format!("\"{op}\""));
        for (alpha_s, alpha_b) in [(255, 255), (102, 153), (255, 153), (102, 255), (255, 0), (0, 255)] {
            let (inside, outside) = run(&mut h, op, alpha_s, alpha_b);
            let (a_s, a_b) = (alpha_s as f64 / 255.0, alpha_b as f64 / 255.0);
            let what = format!("source alpha {alpha_s}, backdrop alpha {alpha_b}");
            check(op, &inside, expected(op, unit(SOURCE), a_s, unit(BACKDROP), a_b), &what);
            // Outside of the shape the source is transparent black. Some operations change the backdrop there.
            check(op, &outside, expected(op, [0.0; 3], 0.0, unit(BACKDROP), a_b), &format!("{what}, outside"));
        }
    }
}

#[test]
fn the_blend_modes_with_other_colors() {
    // The cases of the functions that have branches: dark and light sources and backdrops.
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=8 height=8></canvas><script>var c = document.getElementById('c'), x = c.getContext('2d');</script>"));
    let colors: [[u8; 3]; 6] = [[0, 0, 0], [255, 255, 255], [30, 60, 50], [200, 230, 250], [255, 0, 128], [128, 128, 128]];
    for op in BLEND {
        for cb in colors {
            for cs in colors {
                let got = eval(&mut h, &format!("c.width = 2; x.fillStyle = 'rgb({}, {}, {})'; x.fillRect(0, 0, 2, 2); x.globalCompositeOperation = '{op}'; x.fillStyle = 'rgb({}, {}, {})'; x.fillRect(0, 0, 2, 2); return Array.from(x.getImageData(0, 0, 1, 1).data)", cb[0], cb[1], cb[2], cs[0], cs[1], cs[2]));
                let want = expected(op, cs.map(|v| v as f64 / 255.0), 1.0, cb.map(|v| v as f64 / 255.0), 1.0);
                check(op, &numbers(&got), want, &format!("backdrop {cb:?}, source {cs:?}"));
            }
        }
    }
}

#[test]
fn an_operation_applies_to_each_kind_of_draw_in_the_clipping_region() {
    let mut h = harness(&format!("{PLAIN}<canvas id=c width=8 height=8></canvas><script>var c = document.getElementById('c'), x = c.getContext('2d'); function alphas() {{ const d = x.getImageData(0, 0, 8, 1).data; let s = ''; for (let i = 3; i < d.length; i += 4) s += d[i] === 255 ? 'X' : d[i] === 0 ? '.' : '+'; return s; }}</script>"));
    // `copy` clears the pixels outside of the shape, but only in the clipping region.
    assert_eq!(eval(&mut h, "c.width = 8; x.fillRect(0, 0, 8, 8); x.globalCompositeOperation = 'copy'; x.fillRect(2, 0, 2, 8); return alphas()"), r#""..XX....""#);
    assert_eq!(eval(&mut h, "c.width = 8; x.fillRect(0, 0, 8, 8); x.rect(0, 0, 6, 8); x.clip(); x.globalCompositeOperation = 'copy'; x.fillRect(2, 0, 2, 8); return alphas()"), r#""..XX..XX""#);
    // A stroke, an image, and a path.
    assert_eq!(eval(&mut h, "c.width = 8; x.fillRect(0, 0, 8, 8); x.globalCompositeOperation = 'destination-out'; x.lineWidth = 2; x.moveTo(3, 0); x.lineTo(3, 8); x.stroke(); return alphas()"), r#""XX..XXXX""#);
    assert_eq!(eval(&mut h, "c.width = 8; x.fillRect(0, 0, 4, 8); const s = document.createElement('canvas'); s.width = 2; s.height = 8; s.getContext('2d').fillRect(0, 0, 2, 8); x.globalCompositeOperation = 'source-in'; x.drawImage(s, 3, 0); return alphas()"), r#""...X....""#);
    assert_eq!(eval(&mut h, "c.width = 8; x.fillRect(0, 0, 4, 8); x.globalCompositeOperation = 'xor'; x.rect(2, 0, 4, 8); x.fill(); return alphas()"), r#""XX..XX..""#);
    assert_eq!(eval(&mut h, "c.width = 8; x.fillRect(0, 0, 4, 8); x.globalCompositeOperation = 'destination-over'; x.fillStyle = '#ff0000'; x.fillRect(0, 0, 8, 8); return [Array.from(x.getImageData(0, 0, 1, 1).data), Array.from(x.getImageData(6, 0, 1, 1).data)]"), "[[0,0,0,255],[255,0,0,255]]");
    // `clearRect` and `putImageData` ignore the operation.
    assert_eq!(eval(&mut h, "c.width = 8; x.fillRect(0, 0, 8, 8); x.globalCompositeOperation = 'destination-over'; x.clearRect(0, 0, 2, 8); x.putImageData(new ImageData(2, 1), 4, 0); return alphas()"), r#""..XX..XX""#);
}
