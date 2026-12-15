//! `crypto.subtle` of the Web Cryptography API: the keys, the operations, the errors, and the structured clone
//! of a key. The unit tests of `crypto/*.rs` have the official vectors of each algorithm. The tests here run
//! some of them through the bindings. The attack tests are in `tests/subtle_security.rs`.

mod common;
mod workers;

use common::{harness, Harness};
use gloria::host::{Entropy, FixedText, ManualClock, ScriptedNetwork, ScriptedResponse};
use gloria::page::{Hosts, Page, Viewport};

const PAGE: &str = r#"<!doctype html><script>
const s = crypto.subtle;
const unhex = (t) => new Uint8Array((t.match(/../g) || []).map((x) => parseInt(x, 16)));
const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('');
const text = (t) => new TextEncoder().encode(t);
const failure = (p) => p.then(() => 'no error', (e) => e.name);
const aes = (name, usages, extractable = false, key = '2b7e151628aed2a6abf7158809cf4f3c') => s.importKey('raw', unhex(key), name, extractable, usages);
</script>"#;

fn page() -> Harness {
    harness(PAGE)
}

/// Runs the body of an async function to its end. The clock runs: PBKDF2 uses more than one task.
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

#[test]
fn a_login_page_derives_a_key_and_encrypts_a_password() {
    let mut h = page();
    // The derived key is the PBKDF2 vector of RFC 7914, section 11 (the first 16 bytes). Python's hashlib gives
    // the same bytes, and OpenSSL 4.1.1 gives the same ciphertext for this key (`openssl enc -aes-128-cbc`).
    let got = run(
        &mut h,
        "const base = await s.importKey('raw', text('Password'), 'PBKDF2', false, ['deriveKey', 'deriveBits']);
         const p = { name: 'PBKDF2', salt: text('NaCl'), iterations: 80000, hash: 'SHA-256' };
         const key = await s.deriveKey(p, base, { name: 'AES-CBC', length: 128 }, false, ['encrypt', 'decrypt']);
         const iv = new Uint8Array(16);
         const cipher = await s.encrypt({ name: 'AES-CBC', iv }, key, text('the password'));
         return [hex(await s.deriveBits(p, base, 512)), hex(cipher), new TextDecoder().decode(await s.decrypt({ name: 'AES-CBC', iv }, key, cipher))];",
    );
    assert_eq!(got, r#"["4ddcd8f60b98be21830cee5ef22701f9641a4418d04c0414aeff08876b34ab56a1d425a1225833549adb841b51c9b3176a272bdebba1d078478f62b397f33c8d","36565904d8a36f6c083148071afacbf8","the password"]"#);
}

#[test]
fn the_attributes_of_a_key_are_the_attributes_of_the_standard() {
    let mut h = page();
    let got = run(
        &mut h,
        "const show = (k) => [k.type, k.extractable, k.algorithm, k.usages];
         const k = await aes('aes-cbc', ['decrypt', 'encrypt', 'encrypt'], true);
         const m = await s.generateKey({ name: 'HMAC', hash: 'sha-512' }, false, ['sign', 'verify']);
         const g = await s.generateKey({ name: 'AES-GCM', length: 256 }, true, ['wrapKey', 'encrypt']);
         const b = await s.importKey('raw', new ArrayBuffer(0), { name: 'PBKDF2' }, false, ['deriveBits']);
         return [show(k), show(m), show(g), show(b), String(k), k instanceof CryptoKey, k.algorithm === k.algorithm, k.usages === k.usages, Object.keys(k),
           String(s), s instanceof SubtleCrypto, s.encrypt.length, s.deriveBits.length, (await s.exportKey('raw', g)).byteLength];",
    );
    assert_eq!(
        got,
        r#"[["secret",true,{"name":"AES-CBC","length":128},["encrypt","decrypt"]],["secret",false,{"name":"HMAC","length":1024,"hash":{"name":"SHA-512"}},["sign","verify"]],["secret",true,{"name":"AES-GCM","length":256},["encrypt","wrapKey"]],["secret",false,{"name":"PBKDF2"},["deriveBits"]],"[object CryptoKey]",true,true,true,[],"[object SubtleCrypto]",true,3,2,32]"#
    );
}

#[test]
fn aes_gives_the_vectors_of_nist() {
    let mut h = page();
    // NIST SP 800-38A, F.2.1 and F.5.1 (the first block), and the test case 4 of the specification of GCM.
    let got = run(
        &mut h,
        "const out = [];
         const plain = unhex('6bc1bee22e409f96e93d7e117393172a');
         const cbc = await aes('AES-CBC', ['encrypt', 'decrypt']), ctr = await aes('AES-CTR', ['encrypt', 'decrypt']);
         const c = { name: 'AES-CBC', iv: unhex('000102030405060708090a0b0c0d0e0f') };
         const t = { name: 'AES-CTR', counter: unhex('f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff'), length: 64 };
         out.push(hex(await s.encrypt(c, cbc, plain)).slice(0, 32), hex(await s.decrypt(c, cbc, await s.encrypt(c, cbc, plain))));
         out.push(hex(await s.encrypt(t, ctr, plain)), hex(await s.decrypt(t, ctr, await s.encrypt(t, ctr, plain))));
         const gcm = await aes('AES-GCM', ['encrypt', 'decrypt'], false, 'feffe9928665731c6d6a8f9467308308');
         const g = { name: 'AES-GCM', iv: unhex('cafebabefacedbaddecaf888'), additionalData: unhex('feedfacedeadbeeffeedfacedeadbeefabaddad2') };
         const p = unhex('d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39');
         const e = await s.encrypt(g, gcm, p);
         out.push(hex(e).slice(-32), hex(await s.decrypt(g, gcm, e)) === hex(p), (await s.encrypt({ ...g, tagLength: 96 }, gcm, p)).byteLength - p.length);
         new Uint8Array(e)[0] ^= 1;
         out.push(await failure(s.decrypt(g, gcm, e)), await failure(s.decrypt(c, cbc, new Uint8Array(16))), await failure(s.decrypt(c, cbc, new Uint8Array(15))));
         return out;",
    );
    assert_eq!(
        got,
        r#"["7649abac8119b246cee98e9b12e9197d","6bc1bee22e409f96e93d7e117393172a","874d6191b620e3261bef6864990db6ce","6bc1bee22e409f96e93d7e117393172a","5bc94fbc3221a5db94fae95ae7121a47",true,12,"OperationError","OperationError","OperationError"]"#
    );
}

#[test]
fn hmac_signs_and_verifies() {
    let mut h = page();
    // RFC 4231, the test case 2 with SHA-256, and RFC 2202, the test case 2 with SHA-1.
    let got = run(
        &mut h,
        "const data = text('what do ya want for nothing?');
         const key = (hash) => s.importKey('raw', text('Jefe'), { name: 'HMAC', hash }, false, ['sign', 'verify']);
         const a = await key('SHA-256'), b = await key({ name: 'SHA-1' });
         const mac = await s.sign('HMAC', a, data);
         const bad = mac.slice(0); new Uint8Array(bad)[31] ^= 1;
         return [hex(mac), hex(await s.sign({ name: 'hmac' }, b, data)), await s.verify('HMAC', a, mac, data), await s.verify('HMAC', a, bad, data), await s.verify('HMAC', a, mac.slice(1), data),
           await s.verify('HMAC', b, mac, data), await s.verify('HMAC', a, mac, text('other'))];",
    );
    assert_eq!(got, r#"["5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843","effcdf6ae5eb2fa2d27416d5f184df9c259a7c79",true,false,false,false,false]"#);
}

#[test]
fn hkdf_derives_bits_and_keys() {
    let mut h = page();
    // RFC 5869, the test case 1.
    let got = run(
        &mut h,
        "const base = await s.importKey('raw', new Uint8Array(22).fill(11), 'HKDF', false, ['deriveBits', 'deriveKey']);
         const p = { name: 'HKDF', hash: 'SHA-256', salt: unhex('000102030405060708090a0b0c'), info: unhex('f0f1f2f3f4f5f6f7f8f9') };
         const k = await s.deriveKey(p, base, { name: 'HMAC', hash: 'SHA-256', length: 256 }, true, ['sign']);
         const d = await s.deriveKey(p, base, { name: 'HMAC', hash: 'SHA-512' }, true, ['sign']);
         return [hex(await s.deriveBits(p, base, 336)), hex(await s.exportKey('raw', k)), d.algorithm.length, (await s.deriveBits(p, base, 0)).byteLength,
           await failure(s.deriveBits(p, base)), await failure(s.deriveBits(p, base, null)), await failure(s.deriveBits(p, base, 12)), await failure(s.deriveBits(p, base, 255 * 256 + 8)),
           (await s.deriveKey(p, base, 'PBKDF2', false, ['deriveBits']).catch((e) => e.name))];",
    );
    assert_eq!(
        got,
        r#"["3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865","3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf",1024,0,"OperationError","OperationError","OperationError","OperationError","OperationError"]"#
    );
}

#[test]
fn a_key_goes_out_and_comes_back_in_each_format() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         const k = await aes('AES-GCM', ['encrypt', 'decrypt'], true);
         const jwk = await s.exportKey('jwk', k);
         out.push(jwk, Object.getPrototypeOf(jwk) === Object.prototype, hex(await s.exportKey('raw', await s.importKey('jwk', jwk, 'AES-GCM', true, ['encrypt']))));
         const m = await s.importKey('jwk', { kty: 'oct', k: 'SmVmZQ', alg: 'HS256', use: 'sig', key_ops: ['sign', 'x'], ext: true }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']);
         out.push(m.algorithm.length, (await s.exportKey('jwk', m)).alg);
         for (const [spki, p, usages] of [['30819f300d06092a864886f70d010101050003818d003081890281810191f8727fc4979dc466404c73441577f2381b941dbd773031439db05d16fe6f6828f044e8b85fead345a02a2e32d04377e74c2b5e0fde9b0b8f685016306eac3ed2c65787fa606f330ae15d6be2204cbb36b5b4d687cde78e154a70d6b6798eb3d93d47d044067e9088e6599116631abecae457a2eb1556752dc7dc788e37f6510203010001', { name: 'RSA-OAEP', hash: 'SHA-1' }, ['encrypt']], ['30820120300d06092a864886f70d01010105000382010d00308201080282010100aefcdd1eebe694dc511f3e2e78e42261b5c7a60b5f7e22ae2f70fb08ad20d569b351a7c8fa183ea93e4c6b91abce34a094797fa2e377aba8b55f55c89c8afe604a6631d633ab81632c754d05f0f8d2132d26989320fbbd4bbffe26de7e6eed8613db6e648cf9dc8296fc826fc6a4ebf8c8583ae790f474eedbe11a9c600e012229a544fd849e401d920994fda7709df7175dbd8ac4a77a2811e85dc808d3f992dfa5358e341eb693ae6af0f78d489d3ab0d8d5f196305e670fd5d0ab987760b7891c9800dd052ee418c76bbc40e775392aada351fc7c7fb54a2d66b32574bf6a318f6e6ec0d6d02eeb4ec48326e5624c6ee5d1a29731930fedb76493b88aaaa5020103', { name: 'RSA-PSS', hash: 'SHA-384' }, ['verify']], ['3059301306072a8648ce3d020106082a8648ce3d03010703420004d669ee7304f3c0d7e22ace3e859c8821af09029fe510eb8a8d8b1e7be2bb9962de86fe48bad4dfc498093b7d8016bcdeb76da8099de805a4265f0dcec0e3cc5f', { name: 'ECDSA', namedCurve: 'P-256' }, ['verify']]]) {
           const a = await s.importKey('spki', unhex(spki), p, true, usages);
           const j = await s.exportKey('jwk', a);
           const b = await s.importKey('jwk', j, p, true, usages);
           out.push(a.type, a.algorithm, hex(await s.exportKey('spki', b)) === spki, { ...j, n: j.n && j.n.length });
           if (a.algorithm.publicExponent) out.push(a.algorithm.publicExponent instanceof Uint8Array);
           else out.push((await s.exportKey('raw', b)).byteLength, hex(await s.exportKey('spki', await s.importKey('raw', await s.exportKey('raw', b), p, true, []))) === spki);
         }
         return out;",
    );
    assert_eq!(
        got,
        r#"[{"key_ops":["encrypt","decrypt"],"ext":true,"kty":"oct","k":"K34VFiiu0qar9xWICc9PPA","alg":"A128GCM"},true,"2b7e151628aed2a6abf7158809cf4f3c",32,"HS256","public",{"name":"RSA-OAEP","modulusLength":1025,"publicExponent":{"0":1,"1":0,"2":1},"hash":{"name":"SHA-1"}},true,{"key_ops":["encrypt"],"ext":true,"kty":"RSA","n":172,"e":"AQAB","alg":"RSA-OAEP"},true,"public",{"name":"RSA-PSS","modulusLength":2048,"publicExponent":{"0":3},"hash":{"name":"SHA-384"}},true,{"key_ops":["verify"],"ext":true,"kty":"RSA","n":342,"e":"Aw","alg":"PS384"},true,"public",{"name":"ECDSA","namedCurve":"P-256"},true,{"key_ops":["verify"],"ext":true,"kty":"EC","crv":"P-256","x":"1mnucwTzwNfiKs4-hZyIIa8JAp_lEOuKjYsee-K7mWI","y":"3ob-SLrU38SYCTt9gBa83rdtqAmd6AWkJl8NzsDjzF8"},65,true]"#
    );
}

#[test]
fn the_public_key_of_a_server_verifies_a_signature() {
    let mut h = page();
    // The keys and the signatures are from OpenSSL 4.1.1, as in `crypto/rsa.rs` and `crypto/ecdsa.rs`.
    let got = run(
        &mut h,
        "const out = [], data = text('The message of Gloria');
         for (const [spki, p, how, signature] of [
           ['30819f300d06092a864886f70d010101050003818d003081890281810191f8727fc4979dc466404c73441577f2381b941dbd773031439db05d16fe6f6828f044e8b85fead345a02a2e32d04377e74c2b5e0fde9b0b8f685016306eac3ed2c65787fa606f330ae15d6be2204cbb36b5b4d687cde78e154a70d6b6798eb3d93d47d044067e9088e6599116631abecae457a2eb1556752dc7dc788e37f6510203010001', { name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256' }, 'rsassa-pkcs1-V1_5', '007a83a6cded8aa4c88393296e7a088163adecec35f73d6daa9fa7b84f2cac2b18f4b966d75afde34c6a570a0604b2d8f94e73c6ef9d49e901cd31f73527c6d4f5f0232c960af39e178a6c287f7a7055b9fff98939ac7925e8f178fe4db6cdec386713240717a56f5be2f7861d77b30910c52f3fd4c23225eefa8cfa48d35d3a08'],
           ['30819f300d06092a864886f70d010101050003818d003081890281810191f8727fc4979dc466404c73441577f2381b941dbd773031439db05d16fe6f6828f044e8b85fead345a02a2e32d04377e74c2b5e0fde9b0b8f685016306eac3ed2c65787fa606f330ae15d6be2204cbb36b5b4d687cde78e154a70d6b6798eb3d93d47d044067e9088e6599116631abecae457a2eb1556752dc7dc788e37f6510203010001', { name: 'RSA-PSS', hash: 'SHA-256' }, { name: 'RSA-PSS', saltLength: 32 }, '013ea92ff4a9a8278ceb920d2e69f13f84c7e52fdbd5d63ef910b5704f7a717fac0d680516638e6946a45e2a3bb55766c6d8b2185092af90f0329d259bdfbf43d600fdd56d0ca040c2b68437154b68fe3d017c1424fa0060546820f3c0bb2356f8e803b33e9a672e8dd7a25a00a21d018b14d49751ab8c7fbfae7686381ecf9ea9'],
           ['3059301306072a8648ce3d020106082a8648ce3d03010703420004d669ee7304f3c0d7e22ace3e859c8821af09029fe510eb8a8d8b1e7be2bb9962de86fe48bad4dfc498093b7d8016bcdeb76da8099de805a4265f0dcec0e3cc5f', { name: 'ECDSA', namedCurve: 'P-256' }, { name: 'ECDSA', hash: 'SHA-256' }, '4b1e04aac6f7d1a690b1ed71ea74c4da48cbb13b51acb09976c08718c3b43671cff5938f09ece0990f457ed1a7bdb73a72a95226606b711900728aa4dc46ea30'],
         ]) {
           const k = await s.importKey('spki', unhex(spki), p, false, ['verify']);
           out.push(await s.verify(how, k, unhex(signature), data), await s.verify(how, k, unhex(signature), text('other')), await s.verify(how, k, new ArrayBuffer(0), data));
         }
         return out;",
    );
    assert_eq!(got, "[true,false,false,true,false,false,true,false,false]");
}

/// Entropy that gives the seed of a vector for a request of 20 bytes.
struct Seed;

impl Entropy for Seed {
    fn fill(&mut self, bytes: &mut [u8]) {
        let seed = [0x18, 0xB7, 0x76, 0xEA, 0x21, 0x06, 0x9D, 0x69, 0x77, 0x6A, 0x33, 0xE9, 0x6B, 0xAD, 0x48, 0xE1, 0xDD, 0xA0, 0xA5, 0xEF];
        bytes.iter_mut().zip(seed.iter().cycle()).for_each(|(b, s)| *b = *s);
    }
}

#[test]
fn rsa_oaep_takes_its_seed_from_the_entropy_of_the_host() {
    let (net, clock) = (ScriptedNetwork::new(), ManualClock::new());
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(net.clone()), clock: Box::new(clock.clone()), entropy: Box::new(Seed) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let mut h = Harness { page, net, clock };
    h.page.load_html(PAGE, "http://portal.test/");
    h.settle();
    // The test vectors of PKCS #1 v2.1 of RSA Laboratories, `oaep-vect.txt`, example 1.1.
    let got = run(
        &mut h,
        "const key = await s.importKey('jwk', { kty: 'RSA', n: 'qLOyhK-OtQs4cDSoYPFGxJGfMYdjzWxVmMiuSBGh4KvEx-CwgtaTpef87Wdc9GaFEncsDLxkp0LGxjD1M8jMcvYq6DPEC_JYQumEu3i9v5fAEH1VvbZi9cTg-rmEXLUUjvc5LdOq_5OuHmtme7PUJHYW1PW6ENTP0ibeiNOfFvs', e: 'AQAB' }, { name: 'RSA-OAEP', hash: 'SHA-1' }, true, ['encrypt']);
         const message = unhex('6628194e12073db03ba94cda9ef9532397d50dba79b987004afefe34');
         return [hex(await s.encrypt('RSA-OAEP', key, message)), hex(await s.encrypt({ name: 'RSA-OAEP', label: new Uint8Array(0) }, key, message)).slice(0, 8),
           hex(await s.encrypt({ name: 'RSA-OAEP', label: text('a label') }, key, message)).slice(0, 8) === '354fe67b', (await s.encrypt('RSA-OAEP', key, new Uint8Array(86))).byteLength, await failure(s.encrypt('RSA-OAEP', key, new Uint8Array(87)))];",
    );
    assert_eq!(
        got,
        r#"["354fe67b4a126d5d35fe36c777791a3f7ba13def484e2d3908aff722fad468fb21696de95d0be911c2d3174f8afcc201035f7b6d8e69402de5451618c21a535fa9d7bfc5b8dd9fc243f8cf927db31322d6e881eaa91a996170e657a05a266426d98c88003f8477c1227094a0d9fa1e8c4024309ce1ecccb5210035d47ac72e8a","354fe67b",false,128,"OperationError"]"#
    );
}

#[test]
fn a_key_wraps_a_key() {
    let mut h = page();
    // RFC 3394, section 4.1: the key that wraps and the key data of 128 bits.
    let got = run(
        &mut h,
        "const out = [];
         const kw = await aes('AES-KW', ['wrapKey', 'unwrapKey'], false, '000102030405060708090a0b0c0d0e0f');
         const key = await aes('AES-CBC', ['encrypt'], true, '00112233445566778899aabbccddeeff');
         const wrapped = await s.wrapKey('raw', key, kw, 'AES-KW');
         const back = await s.unwrapKey('raw', wrapped, kw, 'AES-KW', 'AES-CTR', true, ['decrypt']);
         out.push(hex(wrapped), hex(await s.exportKey('raw', back)), back.algorithm.name, back.usages);
         new Uint8Array(wrapped)[0] ^= 1;
         out.push(await failure(s.unwrapKey('raw', wrapped, kw, 'AES-KW', 'AES-CTR', true, ['decrypt'])));
         const gcm = await aes('AES-GCM', ['wrapKey', 'unwrapKey', 'encrypt']);
         const p = { name: 'AES-GCM', iv: new Uint8Array(12) };
         const j = await s.wrapKey('jwk', key, gcm, p);
         const again = await s.unwrapKey('jwk', j, gcm, p, 'AES-CBC', false, ['encrypt']);
         out.push(again.extractable, again.type, hex(await s.encrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, again, text('a'))) === hex(await s.encrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, key, text('a'))));
         out.push(await failure(s.unwrapKey('jwk', j, gcm, p, 'AES-GCM', false, ['encrypt'])), await failure(s.unwrapKey('jwk', j, gcm, p, 'AES-CBC', false, ['decrypt'])));
         out.push(await failure(s.unwrapKey('jwk', await s.encrypt(p, gcm, text('[1')), gcm, p, 'AES-CBC', false, ['decrypt'])), await failure(s.unwrapKey('jwk', await s.encrypt(p, gcm, text('{\"kty\":5}')), gcm, p, 'AES-CBC', false, ['decrypt'])));
         const rsa = await s.importKey('spki', unhex('30820120300d06092a864886f70d01010105000382010d00308201080282010100aefcdd1eebe694dc511f3e2e78e42261b5c7a60b5f7e22ae2f70fb08ad20d569b351a7c8fa183ea93e4c6b91abce34a094797fa2e377aba8b55f55c89c8afe604a6631d633ab81632c754d05f0f8d2132d26989320fbbd4bbffe26de7e6eed8613db6e648cf9dc8296fc826fc6a4ebf8c8583ae790f474eedbe11a9c600e012229a544fd849e401d920994fda7709df7175dbd8ac4a77a2811e85dc808d3f992dfa5358e341eb693ae6af0f78d489d3ab0d8d5f196305e670fd5d0ab987760b7891c9800dd052ee418c76bbc40e775392aada351fc7c7fb54a2d66b32574bf6a318f6e6ec0d6d02eeb4ec48326e5624c6ee5d1a29731930fedb76493b88aaaa5020103'), { name: 'RSA-OAEP', hash: 'SHA-256' }, false, ['wrapKey']);
         out.push((await s.wrapKey('raw', key, rsa, 'RSA-OAEP')).byteLength, await failure(s.wrapKey('raw', gcm, rsa, 'RSA-OAEP')));
         return out;",
    );
    assert_eq!(
        got,
        r#"["1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5","00112233445566778899aabbccddeeff","AES-CTR",["decrypt"],"OperationError",false,"secret",true,"DataError","DataError","DataError","DataError",256,"InvalidAccessError"]"#
    );
}

#[test]
fn each_error_has_the_name_of_the_standard() {
    let mut h = page();
    h.page
        .eval(
            "globalThis.raw = new Uint8Array(16); globalThis.iv = raw; globalThis.hmac = { name: 'HMAC', hash: 'SHA-256' }; globalThis.rsaP = { name: 'RSA-OAEP', hash: 'SHA-256' };
             globalThis.oct = (more) => s.importKey('jwk', { kty: 'oct', k: 'AAAAAAAAAAAAAAAAAAAAAA', ...more }, 'AES-CBC', true, ['encrypt']); 0",
        )
        .unwrap();
    assert_eq!(run(&mut h, "globalThis.cbc = await aes('AES-CBC', ['encrypt']); globalThis.mac = await s.importKey('raw', raw, hmac, true, ['sign']); globalThis.pb = await s.importKey('raw', raw, 'PBKDF2', false, ['deriveKey']); return 1;"), "1");
    for (code, name) in [
        // The conversions of the arguments.
        ("s.encrypt()", "TypeError"),
        ("s.encrypt({}, cbc, raw)", "TypeError"),
        ("s.encrypt({ name: 'AES-CBC' }, cbc, raw)", "TypeError"),
        ("s.encrypt('AES-CBC', cbc, raw)", "TypeError"),
        ("s.encrypt({ name: 'AES-CBC', iv: 'text' }, cbc, raw)", "TypeError"),
        ("s.encrypt({ name: 'AES-CBC', iv }, {}, raw)", "TypeError"),
        ("s.encrypt({ name: 'AES-CBC', iv }, cbc, 'text')", "TypeError"),
        ("s.encrypt({ name: 'AES-CBC', iv }, cbc, new Uint8Array(new SharedArrayBuffer(4)))", "TypeError"),
        ("s.encrypt.call({}, { name: 'AES-CBC', iv }, cbc, raw)", "TypeError"),
        ("s.importKey('text', raw, 'AES-CBC', true, ['encrypt'])", "TypeError"),
        ("s.importKey('raw', raw, 'AES-CBC', true, ['x'])", "TypeError"),
        ("s.importKey('raw', raw, 'AES-CBC', true, 5)", "TypeError"),
        ("s.importKey('raw', {}, 'AES-CBC', true, ['encrypt'])", "TypeError"),
        ("s.importKey('jwk', raw, 'AES-CBC', true, ['encrypt'])", "TypeError"),
        ("s.importKey('raw', raw, { name: 'HMAC', hash: 'SHA-256', length: -1 }, true, ['sign'])", "TypeError"),
        ("s.importKey('raw', raw, { name: 'HMAC', hash: 'SHA-256', length: 2 ** 32 }, true, ['sign'])", "TypeError"),
        ("s.importKey('raw', raw, 'HMAC', true, ['sign'])", "TypeError"),
        // The algorithm of the operation.
        ("s.encrypt('AES-ECB', cbc, raw)", "NotSupportedError"),
        ("s.encrypt('RSAES-PKCS1-v1_5', cbc, raw)", "NotSupportedError"),
        ("s.sign('AES-CBC', cbc, raw)", "NotSupportedError"),
        ("s.importKey('raw', raw, { name: 'HMAC', hash: 'MD5' }, true, ['sign'])", "NotSupportedError"),
        // A long s and a dotless i are not ASCII letters: the names do not match.
        ("s.digest('\\u017fHA-256', raw)", "NotSupportedError"),
        // The operations with a private key.
        ("s.generateKey({ name: 'RSA-OAEP', modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: 'SHA-256' }, true, ['encrypt', 'decrypt'])", "NotSupportedError"),
        ("s.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits'])", "NotSupportedError"),
        ("s.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, true, ['sign'])", "NotSupportedError"),
        ("s.importKey('pkcs8', raw, rsaP, true, ['decrypt'])", "NotSupportedError"),
        ("s.importKey('jwk', { kty: 'RSA', n: 'AQAB', e: 'AQAB', d: 'AQAB' }, rsaP, true, ['decrypt'])", "NotSupportedError"),
        ("s.decrypt('RSA-OAEP', cbc, raw)", "NotSupportedError"),
        ("s.sign('RSASSA-PKCS1-v1_5', cbc, raw)", "NotSupportedError"),
        ("s.sign({ name: 'ECDSA', hash: 'SHA-256' }, cbc, raw)", "NotSupportedError"),
        // The usages and the algorithm of a key.
        ("s.decrypt({ name: 'AES-CBC', iv }, cbc, raw)", "InvalidAccessError"),
        ("s.encrypt({ name: 'AES-CTR', counter: iv, length: 64 }, cbc, raw)", "InvalidAccessError"),
        ("s.verify('HMAC', mac, raw, raw)", "InvalidAccessError"),
        ("s.deriveBits({ name: 'PBKDF2', salt: raw, iterations: 1, hash: 'SHA-1' }, pb, 128)", "InvalidAccessError"),
        ("s.exportKey('raw', cbc)", "InvalidAccessError"),
        ("s.exportKey('raw', pb)", "NotSupportedError"),
        ("s.exportKey('spki', mac)", "NotSupportedError"),
        ("s.importKey('raw', raw, 'AES-CBC', true, [])", "SyntaxError"),
        ("s.importKey('raw', raw, 'AES-CBC', true, ['sign'])", "SyntaxError"),
        ("s.importKey('raw', raw, 'PBKDF2', true, ['deriveBits'])", "SyntaxError"),
        ("s.generateKey({ name: 'AES-CBC', length: 128 }, true, [])", "SyntaxError"),
        ("s.deriveKey({ name: 'PBKDF2', salt: raw, iterations: 1, hash: 'SHA-1' }, pb, { name: 'AES-CBC', length: 128 }, true, [])", "SyntaxError"),
        ("s.importKey('spki', raw, rsaP, true, ['decrypt'])", "SyntaxError"),
        // The parameters.
        ("s.encrypt({ name: 'AES-CBC', iv: new Uint8Array(15) }, cbc, raw)", "OperationError"),
        ("aes('AES-CTR', ['encrypt']).then((k) => s.encrypt({ name: 'AES-CTR', counter: iv, length: 0 }, k, raw))", "OperationError"),
        ("aes('AES-CTR', ['encrypt']).then((k) => s.encrypt({ name: 'AES-CTR', counter: iv, length: 129 }, k, raw))", "OperationError"),
        ("aes('AES-CTR', ['encrypt']).then((k) => s.encrypt({ name: 'AES-CTR', counter: iv, length: 1 }, k, new Uint8Array(33)))", "OperationError"),
        ("aes('AES-GCM', ['encrypt']).then((k) => s.encrypt({ name: 'AES-GCM', iv, tagLength: 100 }, k, raw))", "OperationError"),
        ("aes('AES-GCM', ['encrypt']).then((k) => s.encrypt({ name: 'AES-GCM', iv: new Uint8Array(0) }, k, raw))", "OperationError"),
        ("s.generateKey({ name: 'AES-CBC', length: 100 }, true, ['encrypt'])", "OperationError"),
        ("s.generateKey({ name: 'HMAC', hash: 'SHA-1', length: 0 }, true, ['sign'])", "OperationError"),
        ("s.deriveKey({ name: 'PBKDF2', salt: raw, iterations: 0, hash: 'SHA-1' }, pb, { name: 'AES-CBC', length: 128 }, true, ['encrypt'])", "OperationError"),
        ("s.deriveKey({ name: 'PBKDF2', salt: raw, iterations: 1, hash: 'SHA-1' }, pb, { name: 'AES-CBC', length: 64 }, true, ['encrypt'])", "OperationError"),
        ("s.deriveKey({ name: 'PBKDF2', salt: raw, iterations: 1, hash: 'SHA-1' }, pb, { name: 'HMAC', hash: 'SHA-1', length: 0 }, true, ['sign'])", "TypeError"),
        // The data of a key.
        ("s.importKey('raw', new Uint8Array(15), 'AES-CBC', true, ['encrypt'])", "DataError"),
        ("s.importKey('raw', new Uint8Array(0), hmac, true, ['sign'])", "DataError"),
        ("s.importKey('raw', raw, { ...hmac, length: 120 }, true, ['sign'])", "DataError"),
        ("s.importKey('raw', raw, { ...hmac, length: 129 }, true, ['sign'])", "DataError"),
        ("s.importKey('spki', raw, rsaP, true, ['encrypt'])", "DataError"),
        ("s.importKey('spki', raw, { name: 'ECDSA', namedCurve: 'P-256' }, true, ['verify'])", "DataError"),
        ("s.importKey('raw', raw, { name: 'ECDSA', namedCurve: 'P-384' }, true, ['verify'])", "NotSupportedError"),
        ("oct({})", "no error"),
        ("oct({ alg: 'A128CBC', use: 'enc', key_ops: ['encrypt', 'decrypt'], ext: true })", "no error"),
        ("oct({ kty: 'RSA' })", "DataError"),
        ("oct({ kty: undefined })", "DataError"),
        ("oct({ k: undefined })", "DataError"),
        ("oct({ k: 'AAAAAAAAAAAAAAAAAAAAAA==' })", "DataError"),
        ("oct({ alg: 'A256CBC' })", "DataError"),
        ("oct({ use: 'sig' })", "DataError"),
        ("oct({ key_ops: ['decrypt'] })", "DataError"),
        ("oct({ key_ops: ['encrypt', 'encrypt'] })", "DataError"),
        ("oct({ ext: false })", "DataError"),
        ("s.importKey('jwk', null, 'AES-CBC', true, ['encrypt'])", "DataError"),
    ] {
        assert_eq!(run(&mut h, &format!("return failure({code});")), format!("\"{name}\""), "{code}");
    }
}

#[test]
fn the_length_of_an_hmac_key_can_be_a_number_of_bits() {
    let mut h = page();
    let got = run(
        &mut h,
        "const k = await s.importKey('raw', unhex('ffff'), { name: 'HMAC', hash: 'SHA-1', length: 11 }, true, ['sign']);
         const g = await s.generateKey({ name: 'HMAC', hash: 'SHA-1', length: 9 }, true, ['sign']);
         return [k.algorithm.length, hex(await s.exportKey('raw', k)), (await s.exportKey('raw', g)).byteLength, new Uint8Array(await s.exportKey('raw', g))[1] & 0x7F];",
    );
    assert_eq!(got, r#"[11,"ffe0",2,0]"#);
}

#[test]
fn a_clone_of_a_key_is_the_same_key() {
    let mut h = page();
    let got = run(
        &mut h,
        "const k = await aes('AES-CBC', ['encrypt'], false);
         const data = { name: 'AES-CBC', iv: new Uint8Array(16) };
         const want = hex(await s.encrypt(data, k, text('a')));
         const c = structuredClone({ k, again: k });
         const channel = new MessageChannel();
         const port = await new Promise((r) => { channel.port2.onmessage = (e) => r(e.data); channel.port1.postMessage(k); });
         const window = await new Promise((r) => { onmessage = (e) => r(e.data); postMessage(k, '*'); });
         const b1 = new BroadcastChannel('x'), b2 = new BroadcastChannel('x');
         const broadcast = await new Promise((r) => { b2.onmessage = (e) => r(e.data); b1.postMessage([k]); });
         history.replaceState({ k }, '');
         const out = [c.k !== k, c.k === c.again];
         for (const x of [c.k, port, window, broadcast[0], history.state.k]) out.push(x instanceof CryptoKey && !x.extractable && x.usages.join() === 'encrypt' && x.algorithm.length === 128 && hex(await s.encrypt(data, x, text('a'))) === want);
         return out;",
    );
    assert_eq!(got, "[true,true,true,true,true,true,true]");
}

#[test]
fn a_worker_has_the_functions_and_gets_keys() {
    let mut h = workers::page(&[]);
    h.net.respond(
        "GET",
        "http://portal.test/w.js",
        workers::script(
            "onmessage = async (e) => {
               const s = crypto.subtle, hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('');
               const mac = await s.sign('HMAC', e.data.key, new TextEncoder().encode('what do ya want for nothing?'));
               const base = await s.importKey('raw', new TextEncoder().encode('Password'), 'PBKDF2', false, ['deriveBits']);
               const bits = await s.deriveBits({ name: 'PBKDF2', salt: new TextEncoder().encode('NaCl'), iterations: 80000, hash: 'SHA-256' }, base, 64);
               postMessage([e.data.key instanceof CryptoKey, e.data.key.extractable, hex(mac), hex(bits), await s.generateKey({ name: 'AES-CBC', length: 256 }, true, ['encrypt'])]);
             };",
        ),
    );
    workers::eval(
        &mut h,
        "globalThis.out = null; const w = new Worker('/w.js'); w.onmessage = (e) => { out = e.data; out.push(out[4] instanceof CryptoKey, out[4].algorithm.length); };
         crypto.subtle.importKey('raw', new TextEncoder().encode('Jefe'), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']).then((key) => w.postMessage({ key })); 0",
    );
    for _ in 0..100 {
        workers::run(&mut h);
        h.clock.advance(5.0);
    }
    // RFC 4231, the test case 2, and RFC 7914, section 11.
    assert_eq!(workers::json(&mut h, "out"), r#"[true,false,"5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843","4ddcd8f60b98be21",{},true,256]"#);
}

#[test]
fn a_key_of_another_window_works() {
    let mut h = common::empty();
    h.net.respond("GET", "http://a.test/", ScriptedResponse::html(&format!("{PAGE}<iframe src='/f'></iframe>")));
    h.net.respond("GET", "http://a.test/f", ScriptedResponse::html(PAGE));
    h.page.navigate("http://a.test/");
    h.settle();
    let got = run(
        &mut h,
        "const w = frames[0], k = await aes('AES-CBC', ['encrypt']);
         const bytes = await w.crypto.subtle.encrypt({ name: 'AES-CBC', iv: new Uint8Array(16) }, k, text('a'));
         const c = w.structuredClone(k);
         return [bytes.byteLength, c instanceof w.CryptoKey, c instanceof CryptoKey, c.algorithm.name];",
    );
    assert_eq!(got, r#"[16,true,false,"AES-CBC"]"#);
}
