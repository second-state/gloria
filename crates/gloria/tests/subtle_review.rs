//! `crypto.subtle`: the tests of an independent review. Each test shows a defect that the review found, or an attack
//! that the review tried.

mod common;
mod workers;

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

/// Web Cryptography API, "generateKey" step 7, "importKey" step 8, and "unwrapKey" step 17: the check that a secret key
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

/// The defect: a script that clears each timer id stopped PBKDF2, and the promise never settled. Scripts of pages do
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

/// The defect: the work of these calls did not count as steps, or it counted 10 times too low. A script could stop the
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
        // The ciphers and the hashes of a debug build are much slower.
        let limit = if cfg!(debug_assertions) { 60 } else { 5 };
        assert!(start.elapsed() < Duration::from_secs(limit), "{call}: {:?}", start.elapsed());
        assert!(ended.is_err(), "{call}: 1000 calls need less than 20 million steps");
    }
}

/// The attack: the global scope that waits for PBKDF2 ends, in each way that a script has.
#[test]
fn a_derivation_ends_with_its_global_scope() {
    const DERIVE: &str = "crypto.subtle.importKey('raw', new Uint8Array(9), 'PBKDF2', false, ['deriveBits']).then((k) => crypto.subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-512', salt: new Uint8Array(9), iterations: 2 ** 32 - 1 }, k, 512))";
    let mut h = workers::page(&[("/w.js", &format!("{DERIVE}; setTimeout(() => postMessage('live'), 1);"))]);
    workers::eval(&mut h, "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => { out.push(e.data); }; 0");
    let turn = |h: &mut Harness| {
        for _ in 0..10 {
            h.clock.advance(5.0);
            h.page.pump();
        }
    };
    turn(&mut h);
    assert_eq!(workers::json(&mut h, "out"), r#"["live"]"#);
    h.page.eval("w.terminate()").unwrap();
    // A frame that a script removes, and a frame that a script navigates.
    h.page
        .eval(&format!("for (const i of [0, 1]) {{ const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.eval(`{DERIVE}.then(() => {{ parent.out.push('done'); }}, (e) => {{ parent.out.push(String(e)); }})`); }} 0"))
        .unwrap();
    turn(&mut h);
    h.page.eval("document.querySelectorAll('iframe')[1].remove(); frames[0].location = 'about:blank#x'; frames[0].location = 'about:srcdoc'; document.querySelector('iframe').srcdoc = 'new'; 0").unwrap();
    for _ in 0..20 {
        h.clock.advance(5.0);
        h.page.pump();
    }
    // No work is left.
    let start = Instant::now();
    for _ in 0..100 {
        h.clock.advance(5.0);
        h.page.pump();
    }
    assert!(start.elapsed() < Duration::from_millis(500), "{:?}", start.elapsed());
    assert_eq!(workers::json(&mut h, "out"), r#"["live"]"#);
}

/// The attack: the page defines setters with the names of the attributes. The objects of a key are complete.
#[test]
fn a_setter_of_object_prototype_does_not_take_an_attribute() {
    let mut h = page();
    let got = run(
        &mut h,
        "const taken = [], names = ['length', 'hash', 'name', 'namedCurve', 'modulusLength', 'publicExponent', 'toJSON', 'k', 'alg'];
         const key = await s.importKey('raw', secret, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']);
         const rsa = await s.importKey('jwk', { kty: 'RSA', n: '_'.repeat(170) + '8', e: 'AQAB' }, { name: 'RSA-PSS', hash: 'SHA-1' }, true, ['verify']);
         for (const n of names) Object.defineProperty(Object.prototype, n, { configurable: true, set(v) { taken[taken.length] = n; } });
         const a = key.algorithm, b = rsa.algorithm, j = await s.exportKey('jwk', key);
         for (const n of names) delete Object.prototype[n];
         return [a, b, j.alg, j.k.length, taken.length];",
    );
    assert_eq!(got, r#"[{"name":"HMAC","length":128,"hash":{"name":"SHA-256"}},{"name":"RSA-PSS","modulusLength":1024,"publicExponent":{"0":1,"1":0,"2":1},"hash":{"name":"SHA-1"}},"HS256",22,0]"#);
}

/// The attack: a key that is not extractable goes through the state of the history and through a reload of it.
#[test]
fn a_key_in_the_state_of_the_history_stays_not_extractable() {
    let mut h = page();
    let got = run(
        &mut h,
        "const key = await s.importKey('raw', secret, 'AES-CBC', false, ['encrypt']);
         history.replaceState({ key }, ''); history.pushState(1, '');
         const back = new Promise((r) => { onpopstate = (e) => r(e.state); });
         history.back();
         const state = await back, out = [];
         for (const k of [state.key, history.state.key]) out.push(k.extractable, await failure(s.exportKey('raw', k)), await failure(s.exportKey('jwk', k)), await failure(s.decrypt({ name: 'AES-CBC', iv: secret }, k, secret)), k.usages.join());
         return out;",
    );
    let one = r#"false,"InvalidAccessError","InvalidAccessError","InvalidAccessError","encrypt""#;
    assert_eq!(got, format!("[{one},{one}]"));
}

/// A modulus of 512 bits. The exponent is 3: the forgery of Bleichenbacher (2006) needs a small exponent.
const MODULUS: &str = "935ee1986bb906c9efb9f2c6aa61e4888436682694b24700efac6de6c7c66fa1d0ff2f00d505b9f33ec68f73b5611c4ca414622c2cb53a190277e2fcf71cfdbf";
/// The texts that the private key of `MODULUS` signed for the message "The message of Gloria" and SHA-1. A Python
/// script of the review made them. Only the first text is the encoding of RFC 8017, section 9.2.
const PKCS1: &[(&str, &str)] = &[
    ("the valid signature", "5b7167d9daedab99b729620deff3072670cf221708060cfe522f006bf2d19de78993e1096c1e6f95e5370ab699c04a4d712994b9e7b782ede9a79fcc38d38cf7"),
    ("bytes after the digest", "2ba450f1cf2253d4b6127cfd2d826e452f2ffbbfa3a73ee5f4bcddcdb4a18a053ae8cba12fc7c51b98e9f04763c8f965feaf63e189915bf3bc729c8a87ecd6cf"),
    ("bytes before the DigestInfo", "86708222a7b343227e02cc078c533dc78e8fc2684db101e90977652f73b2c6bcbc9549e92c83dc663c4acd5b4b783d33f7b434f9efbcc19703972efc10639a8c"),
    ("no NULL", "07c8bd0a4fa5af94434aeb90f68e44f490204f14040d230473ec21434257e296658f69b5c4d139e7976a6076adf79c995c06a3ceb03bbaaccf0ffad90c368c4f"),
    ("a long form of a length", "099abe03d9e2ec863b32517f818aa6dfc64264b81428523ef2421acf44e50e8cb2598e193bff3b9c5ce2ec7c125b89458d5d9a5957969ba300fe36cc518291fa"),
    ("the DigestInfo of SHA-256", "614811d7c5d2dd476f2805556705a19e4c244aa24d277105a968aa6f4ab7611bd0ab70a3cd18ced522a3d39514b0b575f0aa0af1e033164db80306d476c6e2b8"),
    ("no DigestInfo", "24e636d2326fd06fb4ff0a55c72dd2467c4ff03fc089ca258f356a1b7bb28d90979e997eee6b2b9dc86ae80c881f49a52b1a5f096a1ab8107dc2636aca0649d4"),
    ("a byte of the padding", "26785992200b6512298b0afac2de1e07432865fd0687ccb9c8c8a7de53e887b9d3de46a47ec7a04ba5cbe8c297af43cef4094b961cc0b08d204a97aba60af89b"),
    ("the block type 2", "42a261ab35db49ec5d4c0af26f564fd73ba387520e0a5aea39eff48610a4efbdad1e6d4d14f5fef3425f8b96ec1dcdde43a198569593fb2bd1bc6b5ee3a053f1"),
    ("the block type 0", "2cc7b3e766a4af90fa2da84bfa0b4c83762afdc6ea46aac35f2de1f958ff4f468ed670c207fd32de3ba69f2afdc9320939ba63589740ed6191432847e306f184"),
    ("the signature plus the modulus", "eed0497246a6b263a6e354d49a54ebaef5058a3d9cb853ff41db6e52ba980d895a93100a4124298923fd9a2a4f21669a153df6e6146cbd06ec1f82c92ff08ab6"),
    ("the modulus minus the signature", "37ed79be90cb5b30389090b8ba6edd621367460f8cac3a029d7d6d7ad4f4d1ba476b4df768e74a5d598f84bd1ba0d1ff32eacd7244fdb72b18d04330be4970c8"),
    ("the modulus", "935ee1986bb906c9efb9f2c6aa61e4888436682694b24700efac6de6c7c66fa1d0ff2f00d505b9f33ec68f73b5611c4ca414622c2cb53a190277e2fcf71cfdbf"),
];
/// The same for RSA-PSS with a salt of 8 bytes (RFC 8017, section 9.1.1).
const PSS: &[(&str, &str)] = &[
    ("the valid signature", "625c23df599f0892403be3081aca32675b4b1bc57bc618465086a11e8b8174dc36780e226b04479fb0424f5d748bb90ce32b7dbcd1e815eec01896f39cec920b"),
    ("the last byte is 0xCC", "23fed3e4d30aa06074fabad6fa75b0ae4891fba4b98c946a7fcbf2371710f2053231f8087f2f875c05bfc9d57126f926c097c2bdb0ddc7fd257e84a1804c37e1"),
    ("the byte before the salt is 2", "86a0f1edad78cad692290e8bcb6bacc87fa93f9c0fdf8fe86942a7c18c7ef8b6a9c817903f5b55c34c8fb4288df6c1a79a38741d1115db5b5e829cb8f4fe213b"),
    ("a byte of the padding is 1", "800ca53c061357859c8b6f132705348b745c4507699e934e45ce0986ac4af97534690397356fcfac42b08939f62249782cb8cb0ead28985a4fcb76dea70eec53"),
];
/// Signatures of ECDSA for the same message and SHA-256: the key, and r and s.
const ECDSA: &[(&str, bool, &str, &str)] = &[
    ("the x coordinate of the sum is n + 3", true, "1554eff4cc8ff0befb24726d66347cbdf68be686944fd870bf00502f32bc44c12ff5043b22c327dc29a028244ed10d5209adbdfb4bf5bbea9caa6c290440ca25", "000000000000000000000000000000000000000000000000000000000000000379c8c49062ae5e51d758e8c7e9662ca3dbd34bec7b5c6d05a61bfafba1da2ceb"),
    ("the key is the base point", true, "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5", "26efcebd0ee9e34a669187e18b3a9122b2f733945b649cc9f9f921e9f9dad8120eadcc7d4193abd4bfa964a50134e28c6d53272c59e4d802ec63eb645b683805"),
    ("the key is the negative base point", true, "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296b01cbd1c01e58065711814b583f061e9d431cca994cea1313449bf97c840ae0a", "26efcebd0ee9e34a669187e18b3a9122b2f733945b649cc9f9f921e9f9dad812911bf504014f5dddb4f72792886931fd3e3b056e3e8991f9880d8cbd91a94c83"),
    ("the sum is the point at infinity", false, "471d3f25f75d69616687cb6593ccb028190c3e22310aa4a3fc98817ffdfeeb99438a389f6c113fa1bb284f337f0d20f2adebbbea734ccc44c9098cb24fbda50d", "770fc9de4be40e2fe61e2017324bbcb0b8385312da163580aead0f8064514f43c76c6515b1d2b6ae00d372e6d6165b4e4dbc03c210e8eef3c2192e41d47c6c2a"),
];

/// The attack: a text that looks like the encoding of a digest, and that the private key signed.
#[test]
fn a_forged_signature_is_false() {
    let mut h = page();
    let setup = format!(
        "globalThis.message = text('The message of Gloria');
         const n = btoa(String.fromCharCode(...unhex('{MODULUS}'))).replace(/\\+/g, '-').replace(/\\//g, '_').replace(/=/g, '');
         globalThis.load = (name) => s.importKey('jwk', {{ kty: 'RSA', n, e: 'Aw' }}, {{ name, hash: 'SHA-1' }}, true, ['verify']);
         globalThis.pkcs1 = await load('RSASSA-PKCS1-v1_5'); globalThis.pss = await load('RSA-PSS'); return 1;"
    );
    assert_eq!(run(&mut h, &setup), "1");
    for (i, (name, signature)) in PKCS1.iter().enumerate() {
        let got = run(&mut h, &format!("return await s.verify('RSASSA-PKCS1-v1_5', pkcs1, unhex('{signature}'), message);"));
        assert_eq!(got, (i == 0).to_string(), "{name}");
    }
    for (i, (name, signature)) in PSS.iter().enumerate() {
        let got = run(&mut h, &format!("const r = []; for (const saltLength of [8, 0, 7, 9, 2 ** 32 - 1]) r.push(await s.verify({{ name: 'RSA-PSS', saltLength }}, pss, unhex('{signature}'), message)); return r;"));
        assert_eq!(got, format!("[{},false,false,false,false]", i == 0), "{name}");
    }
}

/// The points that a random test does not find: the addition gets two equal points or a point and its negative, and the
/// x coordinate of the sum is more than the order of the curve.
#[test]
fn ecdsa_is_correct_for_the_exceptional_points() {
    let mut h = page();
    for (name, valid, key, signature) in ECDSA {
        let got = run(
            &mut h,
            &format!("const k = await s.importKey('raw', unhex('04{key}'), {{ name: 'ECDSA', namedCurve: 'P-256' }}, true, ['verify']); return await s.verify({{ name: 'ECDSA', hash: 'SHA-256' }}, k, unhex('{signature}'), text('The message of Gloria'));"),
        );
        assert_eq!(got, valid.to_string(), "{name}");
    }
}

/// The initialization vector gives the first counter block `0102030405060708090a0b0c fffffffe`: the counter of 32 bits
/// goes from 0xFFFFFFFF to 0 in the data, and the other 96 bits do not change. The result is from OpenSSL 3 (Node.js).
#[test]
fn the_counter_of_gcm_wraps_at_32_bits() {
    let mut h = page();
    let got = run(
        &mut h,
        "const key = await s.importKey('raw', secret, 'AES-GCM', false, ['encrypt']);
         return hex(await s.encrypt({ name: 'AES-GCM', iv: unhex('a2b0fddfb51489653e5c702685395899') }, key, new Uint8Array(64)));",
    );
    assert_eq!(got, r#""2fcd3b962157937e8379451b8f0f3fd67387258452a7a1b5675e538635f6f1bd38a48352d514e519d9bdf98825d1dff464ca823e3342b03435c939fb7cd62f80a93a667a469263f7bf41d6679a5b34b2""#);
}
