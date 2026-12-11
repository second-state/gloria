//! `CompressionStream` and `DecompressionStream` (the Compression Streams Standard) with the formats `deflate`,
//! `deflate-raw`, and `gzip`.
//!
//! The streams of the reference tools were made on macOS with zlib 1.2.12 (`python3 -c "import zlib; ..."`) and
//! with `gzip` of Apple (487.0.1). The note at each stream says how.

mod common;

use common::{harness, Harness};
use gloria::deflate::{compress, Format};

const PAGE: &str = r#"<!doctype html><script>
const hex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
const unhex = (text) => Uint8Array.from(text.match(/../g) || [], (h) => parseInt(h, 16));
const utf8 = (text) => new TextEncoder().encode(text);
const text = (bytes) => new TextDecoder().decode(bytes);
function join(chunks) {
  let size = 0;
  for (const c of chunks) size += c.length;
  const out = new Uint8Array(size);
  let at = 0;
  for (const c of chunks) { out.set(c, at); at += c.length; }
  return out;
}
const same = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);
// Bytes without a pattern.
function noise(count, seed) {
  const out = new Uint8Array(count);
  for (let i = 0; i < count; i++) { seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0; out[i] = seed >>> 24; }
  return out;
}
// Writes the parts to a transform stream and collects its chunks.
async function through(stream, parts) {
  const writer = stream.writable.getWriter();
  const write = (async () => { for (const p of parts) await writer.write(p); await writer.close(); })();
  const chunks = [];
  const read = (async () => { for await (const c of stream.readable) chunks.push(c); })();
  await Promise.all([write, read]);
  return join(chunks);
}
const pack = (format, parts) => through(new CompressionStream(format), parts);
const unpack = (format, parts) => through(new DecompressionStream(format), parts);
function parts(bytes, size) {
  const out = [];
  for (let at = 0; at < bytes.length; at += size) out.push(bytes.subarray(at, at + size));
  return out;
}
// The name of the error of a promise, or 'no error'.
const failure = (promise) => promise.then(() => 'no error', (e) => e.name);
const formats = ['deflate', 'deflate-raw', 'gzip'];
// The data of the streams of the reference tools.
const sentence = utf8('The engine reads the stream in parts. '.repeat(6) + 'A block ends, and the next block starts. '.repeat(5));
const table = Uint8Array.from({ length: 400 }, (_, i) => 32 + (i * i * 7 + Math.floor(i / 3)) % 64);
const mixed = join([table, table.subarray(40, 240), table.subarray(0, 100)]);
</script>"#;

/// A page with the helpers. `light` is true in a run with `GLORIA_GC_STRESS`: a collection at each safepoint
/// makes a loop of the test script over each byte need many minutes, so the tests then use less data and a part
/// of their cases. The code paths are the same.
fn page() -> Harness {
    let mut h = harness(PAGE);
    h.page.eval(&format!("globalThis.light = {}", std::env::var_os("GLORIA_GC_STRESS").is_some())).unwrap();
    h
}

/// Runs the body of an async function and gives its result as JSON, or the text of its error.
fn run(h: &mut Harness, body: &str) -> String {
    h.page
        .eval(&format!(
            "globalThis.result = 'pending'; (async () => {{ {body} }})().then((v) => {{ result = JSON.stringify(v); }}, (e) => {{ result = 'error ' + (e && e.name) + ': ' + (e && e.message); }}); 0"
        ))
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    h.settle();
    h.page.eval("result").unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_classes_have_their_interface() {
    let mut h = page();
    assert_eq!(
        run(&mut h, "const c = new CompressionStream('gzip'), d = new DecompressionStream('deflate');
            return [String(c), String(d), c.readable instanceof ReadableStream, c.writable instanceof WritableStream, d.readable instanceof ReadableStream,
              d.writable instanceof WritableStream, c.readable === c.readable, CompressionStream.length, DecompressionStream.name]"),
        r#"["[object CompressionStream]","[object DecompressionStream]",true,true,true,true,true,1,"DecompressionStream"]"#
    );
}

#[test]
fn a_format_that_is_not_known_is_a_type_error() {
    let mut h = page();
    assert_eq!(
        run(&mut h, "const name = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };
            const out = [];
            for (const format of ['brotli', 'zstd', 'br', 'GZIP', 'deflate ', '', 'zlib', undefined, null, 1]) {
              out.push(name(() => new CompressionStream(format)), name(() => new DecompressionStream(format)));
            }
            out.push(name(() => new CompressionStream()), name(() => CompressionStream('gzip')));
            // The format is a string after the conversion of WebIDL.
            out.push(name(() => new CompressionStream({ toString: () => 'gzip' })));
            return out.join(' ')"),
        format!("\"{}TypeError TypeError no error\"", "TypeError TypeError ".repeat(10))
    );
}

#[test]
fn each_format_goes_there_and_back() {
    let mut h = page();
    let got = run(
        &mut h,
        "const k = light ? 10 : 1;
         const inputs = { empty: new Uint8Array(0), one: Uint8Array.of(7), text: sentence, noise: noise(5000 / k, 1), run: new Uint8Array(40000 / k).fill(65),
            pairs: Uint8Array.from({ length: 30000 / k }, (_, i) => i % 2 ? 9 : 200), mixed: join([noise(3000 / k, 2), sentence, new Uint8Array(3000 / k), sentence]) };
         const out = [];
         for (const format of light ? ['gzip'] : formats) {
           for (const [name, data] of Object.entries(inputs)) {
             const whole = await pack(format, [data]);
             // The parts of the input do not change the stream.
             const small = await pack(format, parts(data, 7).slice(0, 3).concat(parts(data.subarray(21), 997)));
             const one = await unpack(format, [whole]);
             const many = await unpack(format, parts(whole, 3));
             if (!same(whole, small) || !same(one, data) || !same(many, data)) out.push(format + ' ' + name);
             if (name === 'run' && whole.length > 200) out.push(format + ' run is long: ' + whole.length);
             if (name === 'text' && whole.length > data.length / 3) out.push(format + ' text is long: ' + whole.length);
             if (name === 'noise' && whole.length > data.length + 30) out.push(format + ' noise is long: ' + whole.length);
           }
         }
         return out",
    );
    assert_eq!(got, "[]");
}

#[test]
fn a_megabyte_in_one_chunk_and_in_many_chunks() {
    let mut h = page();
    let got = run(
        &mut h,
        "const data = new Uint8Array(1 << 20);
         for (let i = 0; i < data.length; i += sentence.length) data.set(sentence.subarray(0, Math.min(sentence.length, data.length - i)), i);
         data.set(noise(light ? 700 : 70000, 5), 300000);
         // The comparison of each byte is a loop of the script.
         const equal = (a, b) => (light ? a.length === b.length && [0, 299999, 300500, a.length - 1].every((i) => a[i] === b[i]) : same(a, b));
         const whole = await pack('gzip', [data]);
         const many = await pack('gzip', parts(data, 4096));
         const back = await unpack('gzip', [whole]);
         const chunks = [];
         for await (const c of new Blob([whole]).stream().pipeThrough(new DecompressionStream('gzip'))) chunks.push(c.length);
         return [equal(whole, many), equal(back, data), whole.length < 90000, Math.max(...chunks) <= 65536 + 258, chunks.length >= 16]",
    );
    assert_eq!(got, "[true,true,true,true,true]");
}

/// The streams of the reference tools: a stored block, the fixed codes, dynamic codes, and more than one block.
#[test]
fn the_streams_of_the_reference_tools_decompress() {
    let mut h = page();
    let cases = [
        // c = zlib.compressobj(0, zlib.DEFLATED, -15); c.compress(b"stored bytes") + c.flush()
        ("deflate-raw", "010c00f3ff73746f726564206279746573", "utf8('stored bytes')"),
        // zlib.compress(b"hello hello hello hello", 9)
        ("deflate", "78dacb48cdc9c957c8402701680308b1", "utf8('hello hello hello hello')"),
        // Level 9, raw, of `mixed`: one block with dynamic codes and matches.
        (
            "deflate-raw",
            "ddd1e51582600040d1553e42ba4b5aba4b4a4062ff2ddcc21f6cf0ce7d00b7c1bb3b0d78bba431f4aa4715c4b3869cc40b5d5622112929a5f62f11b128e59c4d390b9faa833c8e940a1e46e5ce56ed5ec530b9d1792523971932e1cfc694bae28c26cbb9dfc44b774f14dc35305fbd82002666e08736876e7645ba9161efa2c70bdbcad03a2a0e97a3b5eec9083e68f29e6a836810f66997a62419b8a51d895cd7fc2d789a15bd8c87b2d5cd6961e066fd7771fec7971f",
            "mixed",
        ),
        // c = zlib.compressobj(6, zlib.DEFLATED, 15); c.compress(s[:100]) + c.flush(zlib.Z_FULL_FLUSH) + c.compress(s[100:300])
        // + c.flush(zlib.Z_SYNC_FLUSH) + c.compress(s[300:]) + c.flush(), with s = `sentence`: five blocks, two of them
        // stored blocks without bytes.
        (
            "deflate",
            "789c0ac9485548cd4bcfcc4b55284a4d4c295628010a149700d9b90a99790a05894525c57a0a2114a902000000ffff4a4dcc55c8cc5328482c2a29d65308c9485548cd4bcfcc4b55284a4d4c295628010a149700d9b452e5a89094939f9c0d549952aca3909897025696975a510295282e214a21000000ffff1b140a01b90097f8",
            "sentence",
        ),
        // zlib.compressobj(6, zlib.DEFLATED, 31, 9, zlib.Z_HUFFMAN_ONLY) of s[:120]: dynamic codes without matches.
        (
            "gzip",
            "1f8b080000000000041305c1c10900310845c1565e05a9260d08f9ac1e2241ed9f9dd92e945fa428d969c6454fc92e913cabe9c576a1fc2245c94e332e7a4a7689e4594d2fb60be517294a769a71d153b24b24cf6a7ab15d287fe0951d8178000000",
            "sentence.subarray(0, 120)",
        ),
        // `gzip -9 -c name.txt` with `sentence` in the file: the header has the time and the name of the file.
        (
            "gzip",
            "1f8b080841331c6b02036e616d652e747874000bc9485548cd4bcfcc4b55284a4d4c295628010a149700d9b90a99790a05894525c57a0a21435a95a342524e7e723650654ab18e42625e0a58595e6a450954a2b864e82804003a582ffcb1010000",
            "sentence",
        ),
    ];
    for (format, stream, data) in cases {
        let got = run(&mut h, &format!("const s = unhex('{stream}'); return [same(await unpack('{format}', [s]), {data}), same(await unpack('{format}', parts(s, 1)), {data})]"));
        assert_eq!(got, "[true,true]", "{format}: {stream}");
    }
}

/// The reference tools decompress these streams of the compressor to the data (the check was made with
/// `zlib.decompressobj` of zlib 1.2.12 and with `gzip -dc`). If the compressor changes, make the check again:
/// `cargo run --release -p gloria --example deflate_tool compress gzip < data | gzip -dc | cmp - data`.
#[test]
fn the_streams_of_the_compressor_are_the_streams_that_the_reference_tools_read() {
    let mut h = page();
    let cases = [
        ("gzip", "utf8('hello hello hello hello')", "1f8b08000000000000ffcb48cdc9c957c02001e3513d8d17000000"),
        (
            "deflate",
            "mixed",
            "789cddd1d50dc2000000d1554a29a5d4dddddd5df7df8211f823810d5eee80a70e34f5a980ebc5f69e9d3f723718c5fb8958d0bc202183b211ba6f884f40a87196d9484f797db3c9179b5220c4d5baa0b7020c73a54cf1f16b1e6f2a38ad7826f346af12a4b98576b4db0c6d2eae6ab5fc1dc0031c7c88a367c6972f2b31dca4ed33d5b5182afcf430494cac259c76803269d1caf53b7a1f767608c38e9cab1e4964d1595d49cdb1b93ff8b5284f0dfe37ffaf383f75fec69737010dacb4",
        ),
        ("deflate-raw", "new Uint8Array(2000)", "631805a360148c8251300a46c1900700"),
        ("deflate-raw", "new Uint8Array(0)", "0300"),
        ("deflate", "new Uint8Array(0)", "789c030000000001"),
        ("gzip", "new Uint8Array(0)", "1f8b08000000000000ff03000000000000000000"),
        (
            "gzip",
            "Uint8Array.from({ length: 64 }, (_, i) => (i * 37 + 11) % 256)",
            "1f8b08000000000000ffe33608ad9a7fe4259f7144eda2e36f04cda21b969e7a2f6219d7bce2ec27719bc4b6d517be4ad9a774aebbfc43d629bd67e3b5df0aae59fd5b6efe53f6c89db4fd0ea31a0009e6baff40000000",
        ),
    ];
    for (format, data, stream) in cases {
        assert_eq!(run(&mut h, &format!("return hex(await pack('{format}', [{data}]))")), format!("\"{stream}\""), "{format}: {data}");
    }
    // The stream of the page is the stream of the Rust module.
    assert_eq!(run(&mut h, "return hex(await pack('deflate', [utf8('abc'), utf8('abc')]))"), format!("\"{}\"", hex(&compress(Format::Zlib, b"abcabc"))));
}

#[test]
fn each_chunk_type_of_a_buffer_source_is_data() {
    let mut h = page();
    let got = run(
        &mut h,
        "const b = utf8('0123456789');
         const chunks = [b.buffer.slice(0, 2), new Uint8Array(b.buffer, 2, 2), new DataView(b.buffer, 4, 2), new Uint16Array(b.buffer.slice(6, 8)), new Int8Array(b.buffer, 8, 2), new Uint8Array(0), new ArrayBuffer(0)];
         if (typeof SharedArrayBuffer === 'function') { const s = new SharedArrayBuffer(2); new Uint8Array(s).set([65, 66]); chunks.push(s); } else chunks.push(utf8('AB'));
         const frame = document.createElement('iframe');
         document.body.append(frame);
         chunks.push(new frame.contentWindow.Uint8Array([67]), new frame.contentWindow.ArrayBuffer(1));
         const packed = await pack('gzip', chunks);
         const back = await unpack('gzip', [packed.buffer.slice(0, 5), new DataView(packed.buffer, 5, 3), packed.subarray(8)]);
         return text(back)",
    );
    assert_eq!(got, "\"0123456789ABC\\u0000\"");
}

#[test]
fn a_chunk_that_is_not_a_buffer_source_is_a_type_error() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         for (const make of [() => new CompressionStream('deflate'), () => new DecompressionStream('deflate')]) {
           for (const chunk of ['text', 1, null, undefined, {}, [1, 2], { buffer: new ArrayBuffer(1), byteOffset: 0, byteLength: 1 }, new Blob(['a'])]) {
             const s = make();
             const writer = s.writable.getWriter(), reader = s.readable.getReader();
             const w = failure(writer.write(chunk));
             out.push(await failure(reader.read()) + '/' + await w + '/' + await failure(writer.closed));
           }
         }
         return [...new Set(out)]",
    );
    assert_eq!(got, r#"["TypeError/TypeError/TypeError"]"#);
}

#[test]
fn compressed_data_that_is_not_valid_is_a_type_error() {
    let mut h = page();
    let got = run(
        &mut h,
        "const data = utf8('some data, some data, some data');
         const out = {};
         for (const format of formats) {
           const good = await pack(format, [data]);
           const flipped = good.slice(); flipped[good.length - (format === 'deflate-raw' ? 3 : 1)] ^= 0x55;
           const start = good.slice(); start[0] ^= 0xFF;
           out[format] = [
             // A change of the data or of the checksum.
             await failure(unpack(format, [flipped])),
             await failure(unpack(format, [start])),
             // The end of the input before the end of the stream, at the close.
             await failure(unpack(format, [good.subarray(0, good.length - 1)])),
             await failure(unpack(format, [])),
             // Bytes after the end of the stream: in the same chunk, and in the next chunk.
             await failure(unpack(format, [join([good, Uint8Array.of(0)])])),
             await failure(unpack(format, [good, Uint8Array.of(0)])),
             // An empty chunk after the end is not data.
             await failure(unpack(format, [good, new Uint8Array(0)])),
             // The stream of another format.
             await failure(unpack(format, [await pack(formats[(formats.indexOf(format) + 1) % 3], [data])])),
           ].join(' ');
         }
         // A second member of gzip is data after the end.
         const g = await pack('gzip', [data]);
         out.members = await failure(unpack('gzip', [g, g]));
         return out",
    );
    let each = "TypeError TypeError TypeError TypeError TypeError TypeError no error TypeError";
    assert_eq!(got, format!(r#"{{"deflate":"{each}","deflate-raw":"{each}","gzip":"{each}","members":"TypeError"}}"#));
}

#[test]
fn an_error_makes_the_two_sides_fail_with_the_same_error() {
    let mut h = page();
    let got = run(
        &mut h,
        "const d = new DecompressionStream('gzip');
         const writer = d.writable.getWriter(), reader = d.readable.getReader();
         const write = writer.write(utf8('this is not gzip')).then(() => null, (e) => e);
         const read = await reader.read().then(() => null, (e) => e);
         const closed = await writer.closed.then(() => null, (e) => e);
         const later = await writer.write(utf8('more')).then(() => null, (e) => e);
         return [read instanceof TypeError, read === await write, read === closed, read === later, /not valid/.test(read.message), /magic number/.test(read.message)]",
    );
    assert_eq!(got, "[true,true,true,true,true,true]");
    // The data before the error arrives, if a reader takes it before the chunk with the error.
    let got = run(
        &mut h,
        "const good = await pack('deflate', [sentence]);
         const bad = good.slice(); bad[bad.length - 1] ^= 1;
         const d = new DecompressionStream('deflate');
         const writer = d.writable.getWriter(), reader = d.readable.getReader();
         writer.write(bad.subarray(0, bad.length - 4)).catch(() => {});
         const first = await reader.read();
         writer.write(bad.subarray(bad.length - 4)).catch(() => {});
         writer.close().catch(() => {});
         return [same(first.value, sentence), await failure(reader.read())]",
    );
    assert_eq!(got, r#"[true,"TypeError"]"#);
}

/// Each prefix of a stream is not a complete stream, and each change of one byte gives an error or other data.
/// The decompressor must not panic, and it must stop.
#[test]
fn each_truncation_and_each_change_of_a_small_stream() {
    let mut h = page();
    for format in ["deflate", "deflate-raw", "gzip"] {
        let got = run(
            &mut h,
            &format!(
                "const data = mixed.subarray(0, 260);
                 const good = await pack('{format}', [data]);
                 const wrong = [];
                 const step = light ? 13 : 1;
                 for (let cut = 0; cut < good.length; cut += step) {{
                   if (await failure(unpack('{format}', [good.subarray(0, cut)])) !== 'TypeError') wrong.push('cut ' + cut);
                 }}
                 let errors = 0, other = 0;
                 for (let at = 0; at < good.length; at += step) {{
                   for (const mask of [0x01, 0x10, 0x80, 0xFF]) {{
                     const bad = good.slice(); bad[at] ^= mask;
                     try {{
                       const out = await unpack('{format}', parts(bad, 50));
                       // The fields of the header of gzip that are not data, and the bits that fill the last byte.
                       const free = ('{format}' === 'gzip' && at >= 3 && at < 10) || at === good.length - {{ deflate: 5, 'deflate-raw': 1, gzip: 9 }}['{format}'];
                       if (same(out, data) && !free) wrong.push('byte ' + at + ' mask ' + mask);
                       other++;
                     }} catch (e) {{
                       if (!(e instanceof TypeError)) wrong.push('byte ' + at + ': ' + e);
                       errors++;
                     }}
                   }}
                 }}
                 // Without a checksum, a change of a literal gives other data.
                 return [wrong, good.length > 150, '{format}' === 'deflate-raw' ? errors > (light ? 8 : 100) : errors > 8 * other]"
            ),
        );
        assert_eq!(got, "[[],true,true]", "{format}");
    }
}

/// The compressed form of `count` zeros in the format, two times: a stream of a stream.
fn bomb(format: Format, count: usize) -> (String, usize) {
    let inner = compress(format, &vec![0; count]);
    (hex(&compress(format, &inner)), inner.len())
}

#[test]
fn a_bomb_makes_data_only_when_a_reader_takes_it() {
    let mut h = page();
    let (stream, inner) = bomb(Format::Gzip, 16 << 20);
    assert!(stream.len() / 2 < 2000 && inner < 20_000, "16 MiB of zeros are {} bytes, and {} bytes after the second time", inner, stream.len() / 2);
    // No reader: the two decompressors make one part each, and they wait.
    let got = run(
        &mut h,
        &format!(
            "globalThis.made = 0; globalThis.inner = 0;
             const count = (name) => new TransformStream({{ transform(chunk, controller) {{ globalThis[name] += chunk.length; controller.enqueue(chunk); }} }});
             globalThis.end = new Blob([unhex('{stream}')]).stream().pipeThrough(new DecompressionStream('gzip')).pipeThrough(count('inner'))
               .pipeThrough(new DecompressionStream('gzip')).pipeThrough(count('made'));
             return 1"
        ),
    );
    assert_eq!(got, "1");
    for _ in 0..10 {
        h.settle();
    }
    let made: usize = h.page.eval("made").unwrap().parse().unwrap();
    assert!(made <= 2 * (65536 + 258), "{made} bytes without a reader");
    // A reader that takes three chunks gets three parts, and the decompressors make a few parts more.
    let got = run(&mut h, "const reader = end.getReader(); let size = 0; for (let i = 0; i < 3; i++) size += (await reader.read()).value.length; globalThis.reader = reader; globalThis.taken = size; return size <= 3 * (65536 + 258)");
    assert_eq!(got, "true");
    let made: usize = h.page.eval("made").unwrap().parse().unwrap();
    assert!(made <= 6 * (65536 + 258), "{made} bytes for a reader of three chunks");
    // The reader takes all: the data is complete.
    let got = run(&mut h, "let size = taken, zeros = true; for (;;) { const { value, done } = await reader.read(); if (done) break; size += value.length; zeros &&= light || value.every((b) => b === 0); } return [size === 16 << 20, zeros, made === 16 << 20, inner]");
    assert_eq!(got, format!("[true,true,true,{inner}]"));
}

#[test]
fn the_budget_of_a_task_stops_a_bomb() {
    let mut h = page();
    let (stream, _) = bomb(Format::Zlib, 64 << 20);
    h.page.set_step_budget(3_000_000);
    h.page.take_log();
    // The loop reads all in one task: the work of the decompressor counts as steps of the task.
    let got = h.page.eval(&format!(
        "globalThis.read = 0;
         (async () => {{
           const end = new Blob([unhex('{stream}')]).stream().pipeThrough(new DecompressionStream('deflate')).pipeThrough(new DecompressionStream('deflate'));
           for await (const chunk of end) read += chunk.length;
           read = -1;
         }})(); 0"
    ));
    h.settle();
    let log: Vec<String> = h.page.take_log().into_iter().map(|m| m.text).collect();
    assert!(log.iter().any(|m| m.contains("more steps than the budget")), "{got:?} {log:?}");
    h.page.set_step_budget(0);
    let read: i64 = h.page.eval("read").unwrap().parse().unwrap();
    assert!(read > 0 && read < 32 << 20, "the task stopped after {read} bytes");
}

#[test]
fn too_many_open_streams_are_a_range_error() {
    let mut h = page();
    let got = run(
        &mut h,
        "globalThis.keep = [];
         let error = 'no error';
         try { for (let i = 0; i < 1000; i++) keep.push(new CompressionStream('gzip')); } catch (e) { error = e.name; }
         const held = keep.length;
         // A stream that ended holds no memory.
         for (const s of keep.splice(0, 10)) { s.writable.getWriter().close(); for await (const c of s.readable) {} }
         let more = 0;
         try { for (;;) { keep.push(new DecompressionStream('gzip')); more++; } } catch (e) { error += ' ' + e.name; }
         keep.length = 0;
         return [error, held > 50 && held < 200, more >= 30 && more < 40]",
    );
    assert_eq!(got, r#"["RangeError RangeError",true,true]"#);
    // The streams that no script holds are garbage: new streams are possible after a collection.
    let mut made = 0;
    for _ in 0..30 {
        made += run(&mut h, "let made = 0; try { for (let i = 0; i < 20; i++) { new CompressionStream('gzip'); made++; } } catch (e) {} return made").parse::<usize>().unwrap();
    }
    assert!(made >= 400, "{made} streams in 30 tasks");
}

#[test]
fn the_writable_side_waits_for_the_reader() {
    let mut h = page();
    // The compressed data of 300 000 bytes makes five parts. The write of the chunk ends when a reader took four.
    let got = run(
        &mut h,
        "const packed = await pack('deflate-raw', [new Uint8Array(300000).fill(1)]);
         const d = new DecompressionStream('deflate-raw');
         const writer = d.writable.getWriter(), reader = d.readable.getReader();
         let written = false;
         writer.write(packed).then(() => { written = true; });
         const turns = async () => { for (let i = 0; i < 50; i++) await null; };
         const out = [];
         await turns();
         out.push(written, writer.desiredSize);
         let size = 0;
         for (let i = 0; i < 4; i++) { size += (await reader.read()).value.length; await turns(); out.push(written); }
         size += (await reader.read()).value.length;
         await turns();
         out.push(written, size);
         writer.close();
         out.push((await reader.read()).done);
         return out",
    );
    assert_eq!(got, "[false,0,false,false,false,false,true,300000,true]");
    // The first write of a transform stream waits for the first read (the Streams Standard). After that, the
    // writes of a compressor do not wait while the compressor gives no chunk.
    let got = run(
        &mut h,
        "const c = new CompressionStream('deflate-raw');
         const writer = c.writable.getWriter(), reader = c.readable.getReader();
         let first = false;
         const write = writer.write(utf8('a')).then(() => { first = true; });
         for (let i = 0; i < 50; i++) await null;
         const before = first;
         const read = reader.read();
         await write;
         await writer.write(utf8('b'));
         await writer.write(utf8('c'));
         writer.close();
         return [before, first, hex((await read).value), (await reader.read()).done]",
    );
    assert_eq!(got, format!(r#"[false,true,"{}",true]"#, hex(&compress(Format::Raw, b"abc"))));
}

#[test]
fn a_cancel_and_an_abort_stop_the_stream() {
    let mut h = page();
    let got = run(
        &mut h,
        "const packed = await pack('gzip', [new Uint8Array(500000)]);
         const d = new DecompressionStream('gzip');
         const writer = d.writable.getWriter(), reader = d.readable.getReader();
         const write = failure(writer.write(packed));
         const first = (await reader.read()).value.length;
         await reader.cancel(new RangeError('stop'));
         const c = new CompressionStream('gzip');
         const w2 = c.writable.getWriter(), r2 = c.readable.getReader();
         w2.write(noise(light ? 1000 : 100000, 3)).catch(() => {});
         const read = failure(r2.read());
         await w2.abort(new RangeError('abort'));
         // The write that waited for the reader ends with the error of the closed side. The stream has the reason.
         return [first > 0, await write, await failure(writer.closed), await read, await failure(r2.read()), await failure(w2.closed)]",
    );
    assert_eq!(got, r#"[true,"TypeError","RangeError","RangeError","RangeError","RangeError"]"#);
}

/// The usual code of a page (the example of MDN): a blob through a stream into a response.
#[test]
fn a_blob_goes_through_a_stream_into_a_response() {
    let mut h = page();
    let got = run(
        &mut h,
        "const blob = new Blob(['The quick brown fox jumps over the lazy dog. '.repeat(200)], { type: 'text/plain' });
         const buffer = await new Response(blob.stream().pipeThrough(new CompressionStream('gzip'))).arrayBuffer();
         const packed = new Blob([buffer], { type: 'application/gzip' });
         const back = await new Response(packed.stream().pipeThrough(new DecompressionStream('gzip'))).text();
         const asBlob = await new Response(blob.stream().pipeThrough(new CompressionStream('deflate'))).blob();
         const asBytes = await new Response(asBlob.stream().pipeThrough(new DecompressionStream('deflate'))).bytes();
         // The body of a response is a stream also.
         const viaBody = await new Response(new Response(blob).body.pipeThrough(new CompressionStream('deflate-raw')).pipeThrough(new DecompressionStream('deflate-raw'))).text();
         // A text stream after the decompressor.
         let viaText = '';
         for await (const part of packed.stream().pipeThrough(new DecompressionStream('gzip')).pipeThrough(new TextDecoderStream())) viaText += part;
         const t = await blob.text();
         return [buffer instanceof ArrayBuffer, buffer.byteLength < 400, new Uint8Array(buffer)[0], back === t, asBlob.size < 400, text(asBytes) === t, viaBody === t, viaText === t]",
    );
    assert_eq!(got, "[true,true,31,true,true,true,true,true]");
}
