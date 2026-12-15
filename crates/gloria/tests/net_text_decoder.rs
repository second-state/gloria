//! `TextDecoder` and `TextDecoderStream` for the encodings of the Encoding Standard: the labels, `fatal`,
//! `ignoreBOM`, and a character whose bytes are in two calls.

mod common;
mod workers;

use workers::{ask, eval_worker, json, page};

const HELPERS: &str = "const dec = (label, bytes, options) => new TextDecoder(label, options).decode(Uint8Array.from(bytes));
  const thrown = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };";

fn value(h: &mut common::Harness, expression: &str) -> String {
    json(h, &format!("(() => {{ {HELPERS} return {expression}; }})()"))
}

#[test]
fn the_legacy_multi_byte_encodings_decode() {
    let mut h = page(&[]);
    assert_eq!(
        value(
            &mut h,
            "[dec('gbk', [0xD6, 0xD0, 0xCE, 0xC4, 0x61]), dec('gb18030', [0x81, 0x30, 0x81, 0x30]).codePointAt(0), dec('big5', [0xA4, 0xA4]),
              dec('shift_jis', [0x82, 0xA0]), dec('euc-jp', [0xA4, 0xA2]), dec('euc-kr', [0xB0, 0xA1]),
              dec('iso-2022-jp', [0x1B, 0x24, 0x42, 0x24, 0x22, 0x1B, 0x28, 0x42, 0x61])]"
        ),
        r#"["中文a",128,"中","あ","あ","가","あa"]"#
    );
}

#[test]
fn the_single_byte_encodings_decode() {
    let mut h = page(&[]);
    assert_eq!(
        value(
            &mut h,
            "[dec('windows-1251', [0xC0]), dec('koi8-r', [0xC1]), dec('iso-8859-2', [0xA1]), dec('windows-1252', [0x80]), dec('iso-8859-15', [0xA4]),
              dec('macintosh', [0x80]), dec('x-user-defined', [0x80]).codePointAt(0)]"
        ),
        r#"["А","а","Ą","€","€","Ä",63360]"#
    );
}

#[test]
fn a_label_gives_the_name_of_its_encoding() {
    let mut h = page(&[]);
    assert_eq!(
        value(
            &mut h,
            "[...['GB2312', ' gbk\\n', 'chinese', 'gb18030', 'big5-hkscs', 'sjis', 'x-euc-jp', 'korean', 'csiso2022jp', 'latin1', 'ascii', 'cyrillic', 'koi8-u',
               'utf8', 'unicode', 'utf-16be', 'x-user-defined', 'ISO-8859-8-I'].map((l) => new TextDecoder(l).encoding),
              ...['replacement', 'iso-2022-kr', 'hz-gb-2312', 'utf-7', 'no-such', '', 'gbk\\u00A0'].map((l) => thrown(() => new TextDecoder(l)))]"
        ),
        r#"["gbk","gbk","gbk","gb18030","big5","shift_jis","euc-jp","euc-kr","iso-2022-jp","windows-1252","windows-1252","iso-8859-5","koi8-u","utf-8","utf-16le","utf-16be","x-user-defined","iso-8859-8-i","RangeError","RangeError","RangeError","RangeError","RangeError","RangeError","RangeError"]"#
    );
}

#[test]
fn fatal_throws_for_bytes_that_are_not_valid() {
    let mut h = page(&[]);
    assert_eq!(
        value(
            &mut h,
            "[dec('gbk', [0x61, 0xFF, 0x62]), dec('shift_jis', [0x82]), dec('euc-kr', [0xB0, 0x20]),
              thrown(() => dec('gbk', [0x61, 0xFF], { fatal: true })), thrown(() => dec('shift_jis', [0x82], { fatal: true })),
              thrown(() => dec('big5', [0xA4, 0xA4], { fatal: true })), thrown(() => dec('utf-16le', [0x00, 0xD8], { fatal: true })),
              thrown(() => dec('utf-8', [0xC3], { fatal: true })),
              (() => { const d = new TextDecoder('gbk', { fatal: true }); const a = thrown(() => d.decode(Uint8Array.of(0xD6), { stream: true }) + d.decode(Uint8Array.of(0xFF)));
                return a + ' ' + d.decode(Uint8Array.of(0xD6, 0xD0)); })()]"
        ),
        r#"["a�b","�","� ","TypeError","TypeError","no error","TypeError","TypeError","TypeError 中"]"#
    );
}

#[test]
fn a_character_in_two_calls_decodes_with_stream() {
    let mut h = page(&[]);
    assert_eq!(
        value(
            &mut h,
            "(() => { const parts = (label, list) => { const d = new TextDecoder(label); const out = list.map((b) => d.decode(Uint8Array.from(b), { stream: true })); out.push(d.decode()); return out; };
               const d = new TextDecoder('gbk'); const cut = [d.decode(Uint8Array.of(0xD6), { stream: true }), d.decode(), d.decode(Uint8Array.of(0xD6, 0xD0))];
               return [parts('gbk', [[0xD6], [0xD0, 0xCE], [0xC4]]), parts('gb18030', [[0x81], [0x30], [0x81], [0x30]]).join('').codePointAt(0),
                 parts('iso-2022-jp', [[0x1B], [0x24, 0x42], [0x24], [0x22, 0x1B, 0x28], [0x42, 0x61]]), parts('shift_jis', [[0x82], []]),
                 parts('utf-8', [[0xE4], [0xB8], [0xAD]]), parts('utf-16le', [[0x2D], [0x4E, 0x3D], [0xD8, 0x00], [0xDE]]), cut]; })()"
        ),
        r#"[["","中","文",""],128,["","","","あ","a",""],["","","�"],["","","中",""],["","中","","😀",""],["","�","中"]]"#
    );
}

#[test]
fn the_byte_order_mark_goes_away_once_without_ignore_bom() {
    let mut h = page(&[]);
    assert_eq!(
        value(
            &mut h,
            "(() => { const d = new TextDecoder(); const twice = [d.decode(Uint8Array.of(0xEF, 0xBB, 0xBF, 0x61)), d.decode(Uint8Array.of(0xEF, 0xBB, 0xBF, 0x62))];
               const s = new TextDecoder(); const cut = [s.decode(Uint8Array.of(0xEF, 0xBB), { stream: true }), s.decode(Uint8Array.of(0xBF, 0xEF, 0xBB, 0xBF, 0x61), { stream: true }), s.decode()];
               return [twice, cut.map((t) => [...t].map((c) => c.codePointAt(0))), dec('utf-8', [0xEF, 0xBB, 0xBF, 0x61], { ignoreBOM: true }).length,
                 dec('utf-16le', [0xFF, 0xFE, 0x61, 0x00]), dec('utf-16be', [0xFE, 0xFF, 0x00, 0x61]), dec('utf-16le', [0xFF, 0xFE, 0x61, 0x00], { ignoreBOM: true }).length,
                 dec('utf-16le', [0xEF, 0xBB, 0xBF, 0x61]).length, dec('gbk', [0xEF, 0xBB, 0xBF]).length > 0, new TextDecoder().decode(), new TextDecoder('gbk').decode(new ArrayBuffer(0))]; })()"
        ),
        r#"[["a","b"],[[],[65279,97],[]],2,"a","a",2,2,true,"",""]"#
    );
}

#[test]
fn a_text_decoder_stream_decodes_a_legacy_encoding() {
    let mut h = page(&[]);
    h.page
        .eval(
            "globalThis.result = 'pending'; (async () => { const s = new TextDecoderStream('GB2312'); const w = s.writable.getWriter();
               w.write(Uint8Array.of(0xD6)); w.write(Uint8Array.of(0xD0, 0xCE)); w.write(Uint8Array.of(0xC4)); w.close();
               const out = []; for await (const c of s.readable) out.push(c);
               const f = new TextDecoderStream('big5', { fatal: true }); const fw = f.writable.getWriter(); fw.write(Uint8Array.of(0xFF)).catch(() => 0);
               const failed = await f.readable.getReader().read().then(() => 'no error', (e) => e.name);
               return [s.encoding, out, failed]; })().then((v) => { result = JSON.stringify(v); }, (e) => { result = 'error ' + e; }); 0",
        )
        .unwrap();
    workers::run(&mut h);
    assert_eq!(h.page.eval("result").unwrap(), r#"["gbk",["中","文"],"TypeError"]"#);
}

#[test]
fn a_worker_decodes_a_legacy_encoding() {
    let mut h = eval_worker(&[]);
    assert_eq!(
        ask(
            &mut h,
            "(() => { const d = new TextDecoder('gbk'); return [d.decode(Uint8Array.of(0xD6), { stream: true }) + d.decode(Uint8Array.of(0xD0)), new TextDecoder('sjis').encoding,
               new TextDecoderStream('euc-kr').encoding]; })()"
        ),
        r#"["中","shift_jis","euc-kr"]"#
    );
}

/// The state of a decoder is in Rust. A script cannot give the native functions another object as the state,
/// and the methods need a `TextDecoder` as `this`.
#[test]
fn the_methods_need_a_text_decoder() {
    let mut h = page(&[]);
    assert_eq!(
        value(
            &mut h,
            "[thrown(() => TextDecoder.prototype.decode.call({}, Uint8Array.of(1))), thrown(() => Object.getOwnPropertyDescriptor(TextDecoder.prototype, 'encoding').get.call({})),
              thrown(() => new TextDecoder('gbk').decode('text')), Object.keys(new TextDecoder('gbk')).length]"
        ),
        r#"["TypeError","TypeError","TypeError",0]"#
    );
}

/// The work of a legacy decoder counts as steps of the task.
#[test]
fn the_work_of_a_legacy_decoder_counts_as_steps() {
    let mut h = page(&[]);
    h.page.set_step_budget(10_000);
    let run = h.page.eval("{ const b = new Uint8Array(1 << 20); const d = new TextDecoder('gbk'); for (let i = 0; i < 16; i++) d.decode(b, { stream: true }); 0 }");
    assert!(run.is_err(), "the task decoded 16 MiB with a budget of 10 000 steps");
}
