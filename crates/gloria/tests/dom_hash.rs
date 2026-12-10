//! Hash functions that a page has in its own script. A login page often has MD5 or SHA-256 in JavaScript, and
//! it uses `btoa`, `atob`, and `TextEncoder` on the result. The test checks the results and prints the times.
//!
//! `cargo test --release -p gloria --test dom_hash -- --nocapture` shows the times.

mod common;

use common::harness;

/// MD5 and SHA-256 in the style of the libraries that pages have. The input is 100 000 bytes.
const HASHES: &str = "
function md5(bytes) {
  const K = new Int32Array(64);
  for (let i = 0; i < 64; i++) K[i] = Math.floor(Math.abs(Math.sin(i + 1)) * 4294967296) | 0;
  const S = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
  const n = bytes.length, total = (((n + 8) >> 6) + 1) * 64;
  const m = new Uint8Array(total);
  m.set(bytes);
  m[n] = 0x80;
  const dv = new DataView(m.buffer);
  dv.setUint32(total - 8, (n * 8) >>> 0, true);
  dv.setUint32(total - 4, Math.floor(n / 536870912), true);
  let a0 = 0x67452301, b0 = 0xefcdab89 | 0, c0 = 0x98badcfe | 0, d0 = 0x10325476;
  const w = new Int32Array(16);
  for (let off = 0; off < total; off += 64) {
    for (let j = 0; j < 16; j++) w[j] = dv.getInt32(off + j * 4, true);
    let a = a0, b = b0, c = c0, d = d0;
    for (let i = 0; i < 64; i++) {
      let f, g;
      const r = i >> 4;
      if (r === 0) { f = (b & c) | (~b & d); g = i; }
      else if (r === 1) { f = (d & b) | (~d & c); g = (5 * i + 1) & 15; }
      else if (r === 2) { f = b ^ c ^ d; g = (3 * i + 5) & 15; }
      else { f = c ^ (b | ~d); g = (7 * i) & 15; }
      f = (f + a + K[i] + w[g]) | 0;
      a = d; d = c; c = b;
      const s = S[r * 4 + (i & 3)];
      b = (b + ((f << s) | (f >>> (32 - s)))) | 0;
    }
    a0 = (a0 + a) | 0; b0 = (b0 + b) | 0; c0 = (c0 + c) | 0; d0 = (d0 + d) | 0;
  }
  const out = new DataView(new ArrayBuffer(16));
  [a0, b0, c0, d0].forEach((x, i) => out.setInt32(i * 4, x, true));
  return hex(out.buffer);
}
function sha256(bytes) {
  const K = [], H = [];
  const frac = (x) => ((x - Math.floor(x)) * 4294967296) | 0;
  for (let p = 2; K.length < 64; p++) {
    let prime = true;
    for (let q = 2; q * q <= p; q++) if (p % q === 0) { prime = false; break; }
    if (!prime) continue;
    if (H.length < 8) H.push(frac(Math.sqrt(p)));
    K.push(frac(Math.cbrt(p)));
  }
  const n = bytes.length, total = (((n + 8) >> 6) + 1) * 64;
  const m = new Uint8Array(total);
  m.set(bytes);
  m[n] = 0x80;
  const dv = new DataView(m.buffer);
  dv.setUint32(total - 8, Math.floor(n / 536870912));
  dv.setUint32(total - 4, (n * 8) >>> 0);
  const w = new Int32Array(64);
  const rotr = (x, s) => (x >>> s) | (x << (32 - s));
  for (let off = 0; off < total; off += 64) {
    for (let j = 0; j < 16; j++) w[j] = dv.getInt32(off + j * 4);
    for (let j = 16; j < 64; j++) {
      const x = w[j - 15], y = w[j - 2];
      w[j] = (w[j - 16] + (rotr(x, 7) ^ rotr(x, 18) ^ (x >>> 3)) + w[j - 7] + (rotr(y, 17) ^ rotr(y, 19) ^ (y >>> 10))) | 0;
    }
    let [a, b, c, d, e, f, g, h] = H;
    for (let j = 0; j < 64; j++) {
      const t1 = (h + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + K[j] + w[j]) | 0;
      const t2 = ((rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) | 0;
      h = g; g = f; f = e; e = (d + t1) | 0; d = c; c = b; b = a; a = (t1 + t2) | 0;
    }
    [a, b, c, d, e, f, g, h].forEach((x, i) => { H[i] = (H[i] + x) | 0; });
  }
  const out = new DataView(new ArrayBuffer(32));
  H.forEach((x, i) => out.setInt32(i * 4, x));
  return hex(out.buffer);
}
function hex(buffer) {
  let s = '';
  for (const x of new Uint8Array(buffer)) s += (x < 16 ? '0' : '') + x.toString(16);
  return s;
}
const data = new Uint8Array(100000);
for (let i = 0; i < data.length; i++) data[i] = (i * 31 + 7) & 255;
";

#[test]
fn the_hash_functions_of_a_page_give_the_correct_results() {
    let mut h = harness("<!doctype html><body></body>");
    h.page.eval(HASHES).unwrap();
    let mut timed = |name: &str, code: &str| {
        let start = std::time::Instant::now();
        let result = h.page.eval(code).unwrap_or_else(|e| panic!("{name}: {e}"));
        println!("{name}: {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
        result
    };
    assert_eq!(timed("MD5 of 3 bytes", "md5(new TextEncoder().encode('abc'))"), "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(timed("MD5 in JavaScript, 100 kB", "md5(data)"), "7354f16d06a013232daa23cfa7a092df");
    assert_eq!(timed("SHA-256 in JavaScript, 100 kB", "sha256(data)"), "731620161155f68e1209f22bc34a726bf5a583f40acf23ae55684b674fdbebf2");
    // The text has one byte for each character, as `btoa` needs.
    assert_eq!(
        timed(
            "btoa and atob, 100 kB",
            "globalThis.text = ''; for (let i = 0; i < data.length; i += 1000) text += String.fromCharCode.apply(null, data.subarray(i, i + 1000));
             const back = atob(btoa(text)); back === text && back.length === 100000 && btoa('abc') === 'YWJj'"
        ),
        "true"
    );
    assert_eq!(
        timed(
            "TextEncoder and TextDecoder, 100 kB",
            "const bytes = new TextEncoder().encode(text); const again = new TextDecoder().decode(bytes); again === text && bytes.length > 100000"
        ),
        "true"
    );
    let name = "(f) => { try { return f(); } catch (e) { return e.name; } }";
    assert_eq!(
        h.page
            .eval(&format!(
                "const name = {name};
                 [btoa('\\xff'), atob(' YW Jj\\n'), atob('YWI'), name(() => atob('Y')), name(() => atob('a$==')), name(() => btoa('\\u0100')), btoa(''), atob('')].join('|')"
            ))
            .unwrap(),
        "/w==|abc|ab|InvalidCharacterError|InvalidCharacterError|InvalidCharacterError||"
    );
    h.page.eval("globalThis.native = ''; crypto.subtle.digest('SHA-256', data).then((b) => { native = hex(b); });").unwrap();
    h.settle();
    assert_eq!(h.page.eval("native").unwrap(), "731620161155f68e1209f22bc34a726bf5a583f40acf23ae55684b674fdbebf2");
}
