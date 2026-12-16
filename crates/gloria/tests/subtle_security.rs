//! `crypto.subtle`: the attack tests. A page must not get the bytes of a key that is not extractable, must not
//! change an algorithm in the middle of a call, and must not stop the page with a large number.

mod common;

use common::{harness, Harness};
use gloria::host::ScriptedResponse;
use std::time::{Duration, Instant};

const PAGE: &str = r#"<!doctype html><script>
const s = crypto.subtle;
const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('');
const text = (t) => new TextEncoder().encode(t);
const failure = (p) => p.then(() => 'no error', (e) => e.name);
// The secret: the bytes 0xA5. The text of a value of a spy must not have it.
const secret = new Uint8Array(16).fill(0xA5);
const hidden = (usages, name = 'AES-CBC') => s.importKey('raw', secret, name, false, usages);
const seen = [];
const show = (v) => {
  try {
    if (v instanceof ArrayBuffer) return 'buffer ' + hex(v);
    if (ArrayBuffer.isView(v)) return 'view ' + hex(v.buffer);
    if (Array.isArray(v)) return 'list ' + v.map(show).join(' ');
    if (v !== null && typeof v === 'object') return Object.prototype.toString.call(v) + ' ' + Object.getOwnPropertyNames(v).join();
    return String(v);
  } catch (e) { return 'no text'; }
};
// `define` and no assignment: the prototype can have a setter with the name of an index.
const define = Object.defineProperty;
const record = (line) => define(seen, seen.length, { __proto__: null, value: line, writable: true, enumerable: true, configurable: true });
const spyOn = (names) => {
  for (const k of names) Object.defineProperty(Object.prototype, k, { __proto__: null, get() { record('get ' + k + ' ' + show(this)); return undefined; }, set(v) { record('set ' + k + ' ' + show(v)); define(this, k, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true }); }, configurable: true });
};
const clear = (names) => { for (const k of names) delete Object.prototype[k]; };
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

/// The attack: the page defines accessors on `Object.prototype` with the names that the algorithms use. `then` gets
/// each object that resolves a promise, and `toJSON` gets each object of `JSON.stringify`.
#[test]
fn an_accessor_of_object_prototype_gets_no_secret() {
    let mut h = page();
    let got = run(
        &mut h,
        "const names = ['then', 'toJSON', 'name', 'hash', 'iv', 'length', 'label', 'salt', 'info', 'iterations', 'k', 'kty', 'alg', 'use', 'ext', 'key_ops', 'n', 'e', 'd', 'raw', 'data', 'type', 'usages', 'algorithm', 'get', 'set', 'value', '0', '1', '2'];
         const iv = new Uint8Array(16), cbc = { __proto__: null, name: 'AES-CBC', iv };
         const wrap = await hidden(['wrapKey', 'unwrapKey', 'decrypt']), base = await hidden(['deriveKey'], 'PBKDF2');
         const key = await s.importKey('raw', secret, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']);
         const out = [];
         spyOn(names);
         const p1 = s.wrapKey('jwk', key, wrap, cbc).then((w) => s.unwrapKey('jwk', w, wrap, cbc, { __proto__: null, name: 'HMAC', hash: 'SHA-256' }, false, ['sign']));
         const p2 = s.deriveKey({ __proto__: null, name: 'PBKDF2', hash: 'SHA-256', salt: iv, iterations: 60000 }, base, { __proto__: null, name: 'AES-CBC', length: 128 }, false, ['encrypt']);
         globalThis.done = 0;
         p1.then(() => done++, (e) => { done = String(e); }); p2.then(() => done++, (e) => { done = String(e); });
         await new Promise((r) => { const t = setInterval(() => { if (done === 2 || typeof done === 'string') { clearInterval(t); r(0); } }, 1); });
         clear(names);
         const derived = await s.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: iv, iterations: 60000 }, await s.importKey('raw', secret, 'PBKDF2', false, ['deriveBits']), 128);
         const all = seen.join('\\n');
         return [done, all.includes('a5a5'), all.includes('paWl'), all.includes(hex(derived)), all.includes('get then [object CryptoKey]')];",
    );
    // The spy works: it gets the key objects that resolve a promise of the page. They do not give their bytes.
    assert_eq!(got, "[2,false,false,false,true]");
}

/// The attack: the page changes the functions that a key format could use.
#[test]
fn a_changed_function_of_json_or_of_a_buffer_gets_no_secret() {
    let mut h = page();
    let got = run(
        &mut h,
        "const iv = new Uint8Array(16), cbc = { name: 'AES-CBC', iv };
         const wrap = await hidden(['wrapKey', 'unwrapKey']), key = await s.importKey('raw', secret, 'AES-CBC', true, ['encrypt']);
         const was = [JSON.stringify, JSON.parse];
         JSON.stringify = (v) => { seen.push('stringify'); return '{}'; };
         JSON.parse = (v) => { seen.push('parse'); return {}; };
         String.prototype.toJSON = Array.prototype.toJSON = function () { seen.push('toJSON'); return this; };
         for (const k of ['slice', 'reduce', 'map', 'filter', 'includes', 'every', 'indexOf']) { const f = Array.prototype[k]; Array.prototype[k] = function (...a) { seen.push(k); return f.apply(this, a); }; }
         const back = await s.unwrapKey('jwk', await s.wrapKey('jwk', key, wrap, cbc), wrap, cbc, 'AES-CBC', false, ['encrypt']);
         [JSON.stringify, JSON.parse] = was;
         delete String.prototype.toJSON; delete Array.prototype.toJSON;
         return [back.type, seen.length];",
    );
    assert_eq!(got, r#"["secret",0]"#);
}

/// The attack: each way to read the bytes of a key that is not extractable.
#[test]
fn a_key_that_is_not_extractable_does_not_leave() {
    let mut h = page();
    let got = run(
        &mut h,
        "const key = await hidden(['encrypt']), wrap = await s.generateKey({ name: 'AES-KW', length: 128 }, true, ['wrapKey']);
         Object.defineProperty(key, 'extractable', { value: true });
         Object.defineProperty(key, 'usages', { value: ['decrypt'] });
         key.algorithm.name = 'AES-GCM'; key.algorithm.length = 1;
         const copy = structuredClone(key);
         copy.usages.push('decrypt', 'wrapKey');
         const out = [];
         for (const k of [key, copy]) {
           for (const format of ['raw', 'jwk']) out.push(await failure(s.exportKey(format, k)), await failure(s.wrapKey(format, k, wrap, 'AES-KW')));
           out.push(await failure(s.decrypt({ name: 'AES-CBC', iv: secret }, k, secret)), await failure(s.encrypt({ name: 'AES-CBC', iv: secret }, k, secret)));
         }
         const get = (n) => Object.getOwnPropertyDescriptor(CryptoKey.prototype, n).get.call(key);
         out.push(get('extractable'), JSON.stringify(get('usages')), Reflect.ownKeys(copy).length, JSON.stringify(copy), copy.algorithm.name, hex(await new Response(key).arrayBuffer()) === hex(text('[object CryptoKey]')));
         return out;",
    );
    let refused = r#""InvalidAccessError","InvalidAccessError","InvalidAccessError","InvalidAccessError","InvalidAccessError","no error""#;
    assert_eq!(got, format!(r#"[{refused},{refused},false,"[\"encrypt\"]",0,"{{}}","AES-CBC",true]"#));
}

/// The attack: an object that looks like a key.
#[test]
fn an_object_that_is_not_a_key_is_refused() {
    let mut h = page();
    let got = run(
        &mut h,
        "const key = await hidden(['encrypt']), out = [];
         for (const k of [Object.create(CryptoKey.prototype), Object.create(key), new Proxy(key, {}), { type: 'secret', extractable: true, algorithm: { name: 'AES-CBC' }, usages: ['encrypt'] }, null, new Blob(['x']), new CompressionStream('gzip')]) {
           out.push(await failure(s.encrypt({ name: 'AES-CBC', iv: secret }, k, secret)));
         }
         try { Object.create(key).type; } catch (e) { out.push(e.name); }
         for (const C of [CryptoKey, SubtleCrypto]) try { new C(); } catch (e) { out.push(e.name); }
         const bare = Object.setPrototypeOf(await hidden(['encrypt']), null);
         out.push((await s.encrypt({ name: 'AES-CBC', iv: secret }, bare, secret)).byteLength);
         return out;",
    );
    assert_eq!(got, r#"["TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError",32]"#);
}

/// The attack: a getter of the parameters detaches or changes the buffers of the call. The bytes of the parameters
/// are the bytes after the last getter, and the algorithm does not see a buffer that a script can change.
#[test]
fn a_getter_that_detaches_a_buffer_does_not_break_the_call() {
    let mut h = page();
    let got = run(
        &mut h,
        "const key = await s.importKey('raw', secret, 'AES-GCM', false, ['encrypt']), out = [];
         const detach = (b) => structuredClone(b, { transfer: [b] });
         const iv = new Uint8Array(12), plain = { name: 'AES-GCM', iv };
         const want = hex(await s.encrypt(plain, key, text('data')));
         const empty = hex(await s.encrypt(plain, key, new Uint8Array(0)));
         // The additional data loses its bytes in the getter of the IV.
         const aad = text('aad');
         out.push(hex(await s.encrypt({ name: 'AES-GCM', additionalData: aad, get iv() { detach(aad.buffer); return iv; } }, key, text('data'))) === want, aad.length);
         // The data loses its bytes in a getter.
         const data = text('data');
         out.push(hex(await s.encrypt({ get name() { if (data.length) detach(data.buffer); return 'AES-GCM'; }, iv }, key, data)) === empty);
         // The IV loses its bytes in a later getter.
         const lost = new Uint8Array(12);
         out.push(await failure(s.encrypt({ name: 'AES-GCM', iv: lost, get tagLength() { detach(lost.buffer); return 128; } }, key, text('data'))));
         // A buffer that gets smaller in a getter.
         const small = new ArrayBuffer(16, { maxByteLength: 16 }), view = new Uint8Array(small, 8);
         out.push(hex(await s.encrypt({ get name() { small.resize(0); return 'AES-GCM'; }, iv }, key, view)) === empty);
         // The change after the call has no effect.
         const late = text('data'), p = s.encrypt(plain, key, late);
         late.fill(0); iv.fill(9);
         out.push(hex(await p) === want);
         // The name changes between the two reads: the first read decides.
         let reads = 0;
         iv.fill(0);
         out.push(hex(await s.encrypt({ get name() { return reads++ ? 'AES-CBC' : 'AES-GCM'; }, iv }, key, text('data'))) === want, reads);
         // A getter that calls the API again, and a getter that throws.
         out.push(hex(await s.encrypt({ name: 'AES-GCM', get iv() { s.encrypt(plain, key, text('x')); return iv; } }, key, text('data'))) === want);
         out.push(await failure(s.encrypt({ name: 'AES-GCM', get iv() { throw new RangeError('x'); } }, key, text('data'))));
         return out;",
    );
    assert_eq!(got, r#"[true,0,true,"OperationError",true,true,true,2,true,"RangeError"]"#);
}

/// The attack: a key import whose getters change the buffer of the key or the list of the usages.
#[test]
fn the_conversion_of_a_key_reads_each_member_one_time() {
    let mut h = page();
    let got = run(
        &mut h,
        "const order = [];
         const jwk = new Proxy({ kty: 'oct', k: 'paWlpaWlpaWlpaWlpaWlpQ' }, { get(t, k) { order.push(String(k)); return t[k]; }, has() { order.push('has'); return true; } });
         const key = await s.importKey('jwk', jwk, 'AES-CBC', true, ['encrypt']);
         const bytes = new Uint8Array(16).fill(1);
         const b = await s.importKey('raw', bytes, { get name() { bytes.fill(2); return 'AES-CBC'; } }, true, { *[Symbol.iterator]() { yield 'encrypt'; } });
         return [order.join(), hex(await s.exportKey('raw', key)), hex(await s.exportKey('raw', b))];",
    );
    assert_eq!(got, r#"["alg,crv,d,dp,dq,e,ext,k,key_ops,kty,n,oth,p,q,qi,use,x,y","a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5","02020202020202020202020202020202"]"#);
}

/// The attack: a frame of another origin gets a key in a message. It can use the key, and it cannot read it or get an
/// object of the page with it.
#[test]
fn a_frame_of_another_origin_gets_only_the_key() {
    let mut h = common::empty();
    h.net.respond("GET", "http://a.test/", ScriptedResponse::html(&format!("{PAGE}<iframe src='http://b.test/f'></iframe>")));
    h.net.respond(
        "GET",
        "http://b.test/f",
        ScriptedResponse::html(&format!(
            "{PAGE}<script>var got = 'nothing'; onmessage = async (e) => {{ const k = e.data; got = [k instanceof CryptoKey, Object.getPrototypeOf(Object.getPrototypeOf(k)) === Object.prototype, k.algorithm.constructor === Object,
               await failure(s.exportKey('raw', k)), (await s.encrypt({{ name: 'AES-CBC', iv: new Uint8Array(16) }}, k, text('a'))).byteLength].join(); }};</script>"
        )),
    );
    h.page.navigate("http://a.test/");
    h.settle();
    assert_eq!(run(&mut h, "frames[0].postMessage(await hidden(['encrypt']), '*'); return 1;"), "1");
    for _ in 0..5 {
        h.clock.advance(5.0);
        h.settle();
    }
    assert_eq!(h.page.eval_in_frame(0, "got").unwrap(), "true,true,true,InvalidAccessError,16");
}

/// The attack: a number of iterations that needs hours. Each part is a task of its own, and the page stays live.
#[test]
fn a_large_number_of_iterations_does_not_stop_the_page() {
    let mut h = page();
    h.page.eval("globalThis.state = 'wait'; hidden(['deriveBits'], 'PBKDF2').then((k) => s.deriveBits({ name: 'PBKDF2', hash: 'SHA-512', salt: secret, iterations: 2 ** 32 - 1 }, k, 4096)).then(() => { state = 'done'; }, (e) => { state = e.name; }); globalThis.ticks = 0; setInterval(() => ticks++, 1); 0").unwrap();
    let start = Instant::now();
    for _ in 0..20 {
        h.clock.advance(5.0);
        h.page.pump();
    }
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    assert_eq!(h.page.eval("state").unwrap(), "wait");
    assert!(h.page.eval("ticks").unwrap().parse::<u32>().unwrap() >= 10);
    // A new document ends the work of the old one.
    h.page.load_html("<p>new</p>", "http://portal.test/new");
    h.settle();
    assert_eq!(h.page.eval("typeof state").unwrap(), "undefined");
}

/// A host can give a task few steps. PBKDF2 uses more tasks then.
#[test]
fn a_small_step_budget_makes_the_parts_smaller() {
    let mut h = page();
    h.page.set_step_budget(1_000_000);
    let got = run(&mut h, "const k = await s.importKey('raw', text('Password'), 'PBKDF2', false, ['deriveBits']); return hex(await s.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: text('NaCl'), iterations: 80000 }, k, 64));");
    // RFC 7914, section 11.
    assert_eq!(got, r#""4ddcd8f60b98be21""#);
}

/// The attack: a long salt and a long result. The salt must not count again for each block of the result.
#[test]
fn a_long_salt_with_a_long_result_does_not_multiply_the_work() {
    let mut h = page();
    let start = Instant::now();
    let got = run(&mut h, "const k = await hidden(['deriveBits'], 'PBKDF2'); return (await s.deriveBits({ name: 'PBKDF2', hash: 'SHA-1', salt: new Uint8Array(16 << 20), iterations: 1 }, k, 20 * 8 * 4000)).byteLength;");
    assert_eq!(got, "80000");
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
}

/// The attack: a loop of signatures, and a cipher of a large buffer again and again. The work counts as steps.
#[test]
fn the_work_of_an_operation_counts_as_steps_of_the_task() {
    for call in ["s.encrypt({ name: 'AES-CBC', iv: secret }, aes, big)", "s.verify('HMAC', mac, secret, big)", "s.verify('RSASSA-PKCS1-v1_5', rsa, new Uint8Array(2048), secret)"] {
        let mut h = page();
        run(
            &mut h,
            "globalThis.big = new Uint8Array(1 << 20); globalThis.aes = await hidden(['encrypt']);
             globalThis.mac = await s.importKey('raw', secret, { name: 'HMAC', hash: 'SHA-256' }, false, ['verify']);
             globalThis.rsa = await s.importKey('jwk', { kty: 'RSA', n: '_'.repeat(2730) + '8', e: 'AQAB' }, { name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256' }, false, ['verify']).catch((e) => e.name);",
        );
        assert_eq!(h.page.eval("rsa.algorithm.modulusLength").unwrap(), "16384");
        h.page.take_log();
        let start = Instant::now();
        let _ = h.page.eval(&format!("globalThis.count = 0; for (; count < 1e6; count++) {call}; 0"));
        // The ciphers and the hashes of a debug build are much slower.
        let limit = if cfg!(debug_assertions) { 300 } else { 30 };
        assert!(start.elapsed() < Duration::from_secs(limit), "{call}: {:?}", start.elapsed());
        let count: f64 = h.page.eval("count").unwrap().parse().unwrap();
        assert!((1.0..1000.0).contains(&count), "{call}: {count}");
    }
}

/// The attack: a key with a size that makes the work of one operation too large, or that is not a key.
#[test]
fn a_hostile_public_key_is_refused() {
    let mut h = page();
    let got = run(
        &mut h,
        "const b64 = (bytes) => btoa(String.fromCharCode(...bytes)).replace(/\\+/g, '-').replace(/\\//g, '_').replace(/=/g, '');
         const ones = (n) => b64(new Uint8Array(n).fill(255));
         const rsa = (n, e) => s.importKey('jwk', { kty: 'RSA', n, e }, { name: 'RSA-OAEP', hash: 'SHA-1' }, true, ['encrypt']).then((k) => k.algorithm.modulusLength, (e) => e.name);
         const ec = (x, y) => failure(s.importKey('jwk', { kty: 'EC', crv: 'P-256', x, y }, { name: 'ECDSA', namedCurve: 'P-256' }, true, ['verify']));
         return [await rsa(ones(256), 'AQAB'), await rsa(ones(2048), 'AQAB'), await rsa(ones(2049), 'AQAB'), await rsa(ones(1 << 16), 'AQAB'), await rsa(ones(32), 'AQAB'), await rsa('', 'AQAB'), await rsa(ones(256), ones(5)), await rsa(ones(256), ones(256)),
           await rsa(ones(256), 'AQ'), await rsa(ones(256), 'AA'), await rsa(ones(256), 'BA'), await rsa(b64(new Uint8Array(256).fill(254)), 'AQAB'),
           await ec(ones(32), ones(32)), await ec(b64(new Uint8Array(32)), b64(new Uint8Array(32))), await ec('AA', 'AA')];",
    );
    let refused = [r#""DataError""#; 13].join(",");
    assert_eq!(got, format!("[2048,16384,{refused}]"));
}

/// The attack: the keys and the results take the memory of the page. They count for the heap limit.
#[test]
fn the_memory_of_keys_and_results_has_a_limit() {
    let mut h = page();
    h.page.set_heap_limit(32 << 20);
    let got = run(
        &mut h,
        "const k = await hidden(['deriveBits'], 'PBKDF2'), key = await hidden(['encrypt']);
         return [await failure(s.generateKey({ name: 'HMAC', hash: 'SHA-1', length: 2 ** 32 - 1 }, true, ['sign'])),
           await failure(s.deriveBits({ name: 'PBKDF2', hash: 'SHA-1', salt: secret, iterations: 1 }, k, 2 ** 32 - 8)),
           await failure(s.encrypt({ name: 'AES-CBC', iv: secret }, key, new Uint8Array(14 << 20)).then(() => s.encrypt({ name: 'AES-CBC', iv: secret }, key, new Uint8Array(20 << 20))))];",
    );
    assert_eq!(got, r#"["RangeError","RangeError","RangeError"]"#);
    h.page.take_events();
    // This function collects all garbage. Else the garbage of the calls above decides how many copies fit.
    h.page.heap_parts();
    let _ = h.page.eval("globalThis.keep = []; (async () => { const key = await s.generateKey({ name: 'HMAC', hash: 'SHA-1', length: 1 << 23 }, true, ['sign']); for (let i = 0; i < 1000; i++) keep.push(structuredClone(key)); })(); 0");
    h.settle();
    let held: u32 = h.page.eval("keep.length").unwrap().parse().unwrap();
    assert!((1..40).contains(&held), "{held}");
}
