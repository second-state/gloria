//! `crypto.subtle`: the tests of an independent review. Each test shows a defect that the review found, or an attack
//! that the review tried.

mod common;

use common::{harness, Harness};
use std::time::{Duration, Instant};

const PAGE: &str = r#"<!doctype html><script>
const s = crypto.subtle;
const unhex = (t) => new Uint8Array((t.match(/../g) || []).map((x) => parseInt(x, 16)));
const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('');
const text = (t) => new TextEncoder().encode(t);
const failure = (p) => p.then(() => 'no error', (e) => e.name);
const secret = new Uint8Array(16).fill(0xA5);
</script>"#;

fn page() -> Harness {
    harness(PAGE)
}

fn run(h: &mut Harness, body: &str) -> String {
    h.page
        .eval(&format!(
            "globalThis.result = 'pending'; (async () => {{ {body} }})().then((v) => {{ result = JSON.stringify(v); }}, (e) => {{ result = 'error ' + (e && e.name) + ': ' + (e && e.message); }}); 0"
        ))
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    for _ in 0..200 {
        h.settle();
        if h.page.eval("result").unwrap() != "pending" {
            break;
        }
        h.clock.advance(5.0);
    }
    h.page.eval("result").unwrap()
}

/// has a usage is the last one. An error of the algorithm or of the data comes first.
#[test]
fn an_empty_list_of_usages_is_the_last_error() {
    let mut h = page();
    let got = run(
        &mut h,
        "const hmac = { name: 'HMAC', hash: 'SHA-1' }, gcm = { name: 'AES-GCM', iv: secret }, out = [];
         for (const usages of [[], ['encrypt'], ['sign']]) {
           out.push(await failure(s.generateKey({ name: 'AES-CBC', length: 127 }, true, usages)), await failure(s.generateKey({ ...hmac, length: 0 }, true, usages)),
             await failure(s.importKey('raw', new Uint8Array(5), 'AES-CBC', true, usages)), await failure(s.importKey('raw', new Uint8Array(0), hmac, true, usages)),
             await failure(s.importKey('jwk', { kty: 'oct', k: 'AAAAAAAAAAAAAAAAAAAAAA', alg: 'A256CBC' }, 'AES-CBC', true, usages)));
         }
         const key = await s.importKey('raw', secret, 'AES-GCM', false, ['encrypt', 'unwrapKey']);
         const wrapped = await s.encrypt(gcm, key, new Uint8Array(5));
         out.push(await failure(s.unwrapKey('raw', wrapped, key, gcm, 'AES-CBC', true, [])));
         // Valid data without a usage.
         out.push(await failure(s.generateKey({ name: 'AES-CBC', length: 128 }, true, [])), await failure(s.generateKey(hmac, true, [])));
         for (const name of ['AES-CBC', 'AES-KW', hmac, 'PBKDF2', 'HKDF']) out.push(await failure(s.importKey('raw', secret, name, false, [])));
         return out;",
    );
    let empty = r#""OperationError","OperationError","DataError","DataError","DataError""#;
    let encrypt = r#""OperationError","SyntaxError","DataError","SyntaxError","DataError""#;
    let sign = r#""SyntaxError","OperationError","SyntaxError","DataError","SyntaxError""#;
    let syntax = [r#""SyntaxError""#; 7].join(",");
    assert_eq!(got, format!(r#"[{empty},{encrypt},{sign},"DataError",{syntax}]"#));
}

/// RFC 7518, section 2: a `Base64urlUInt` has the smallest number of octets. Section 6.3.1.1 names the extra zero octet.
#[test]
fn a_number_of_a_json_web_key_has_no_leading_zero() {
    let mut h = page();
    let got = run(
        &mut h,
        "const b64 = (bytes) => btoa(String.fromCharCode(...bytes)).replace(/\\+/g, '-').replace(/\\//g, '_').replace(/=/g, '');
         const n = new Uint8Array(128).fill(0xFF), zero = (b) => [0, ...b];
         const load = (n, e) => failure(s.importKey('jwk', { kty: 'RSA', n: b64(n), e: b64(e) }, { name: 'RSA-OAEP', hash: 'SHA-1' }, true, ['encrypt']));
         return [await load(n, [1, 0, 1]), await load(zero(n), [1, 0, 1]), await load(n, [0, 1, 0, 1])];",
    );
    assert_eq!(got, r#"["no error","DataError","DataError"]"#);
}

/// this to stop the timers of other scripts.
#[test]
fn a_script_that_clears_each_timer_does_not_stop_a_derivation() {
    let mut h = page();
    for clear in ["clearTimeout", "clearInterval", "cancelIdleCallback"] {
        let got = run(
            &mut h,
            &format!(
                "const key = await s.importKey('raw', text('Password'), 'PBKDF2', false, ['deriveBits']);
                 const bits = s.deriveBits({{ name: 'PBKDF2', hash: 'SHA-256', salt: text('NaCl'), iterations: 80000 }}, key, 64);
                 let own = 0;
                 const last = setTimeout(() => {{ own++; }}, 0); setInterval(() => {{ own++; }}, 0); requestIdleCallback(() => {{ own++; }});
                 for (let id = 0; id < last + 10; id++) {clear}(id);
                 return [hex(await bits), own];"
            ),
        );
        // RFC 7914, section 11. The functions stop the timers of the script.
        assert_eq!(got, r#"["4ddcd8f60b98be21",0]"#, "{clear}");
    }
}

/// page for minutes with one task.
#[test]
fn each_call_with_a_large_input_counts_its_work() {
    for call in [
        "s.digest('SHA-256', big)",
        "s.digest('SHA-512', big)",
        "s.importKey('jwk', { kty: 'oct', k: long }, { name: 'HMAC', hash: 'SHA-1' }, false, ['sign'])",
        "s.importKey('jwk', { kty: 'RSA', n: long, e: 'AQAB' }, { name: 'RSA-PSS', hash: 'SHA-1' }, false, ['verify'])",
        "s.importKey('jwk', { kty: 'oct', k: 'AA', x: long, y: long, use: long }, { name: 'HMAC', hash: 'SHA-1' }, false, ['sign'])",
        "s.exportKey('jwk', mac)",
        "s.deriveBits({ name: 'PBKDF2', hash: 'SHA-1', salt: secret, iterations: 1 }, base, 1)",
        "s.deriveKey({ name: 'PBKDF2', hash: 'SHA-1', salt: secret, iterations: 1 }, base, { name: 'AES-CBC', length: 1 }, false, ['encrypt'])",
    ] {
        let mut h = page();
        let ready = run(
            &mut h,
            "globalThis.big = new Uint8Array(8 << 20); globalThis.long = 'A'.repeat(8 << 20);
             globalThis.mac = await s.importKey('raw', big, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']);
             globalThis.base = await s.importKey('raw', big, 'PBKDF2', false, ['deriveBits', 'deriveKey']);
             return 1;",
        );
        assert_eq!(ready, "1");
        h.page.set_step_budget(20_000_000);
        let start = Instant::now();
        let ended = h.page.eval(&format!("globalThis.count = 0; for (; count < 1000; count++) {call}; 0"));
        // 20 million steps are about 0.1 s. `S.copyBuffer` is slower than its steps.
        assert!(start.elapsed() < Duration::from_secs(5), "{call}: {:?}", start.elapsed());
        assert!(ended.is_err(), "{call}: 1000 calls need less than 20 million steps");
    }
}
