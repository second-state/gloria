// The Compression Streams Standard: `CompressionStream` and `DecompressionStream` with the formats `deflate`,
// `deflate-raw`, and `gzip`. The compressor and the decompressor are in Rust (`compression.rs`, `crate::deflate`).
//
// The value of the file is a function. `$` has the internal functions of Rust, and `S` has the shared values.
(function ($, hooks, S) {
  'use strict';
  const win = globalThis;
  const { expose, str } = S;
  const { bufferOf, wanted } = S.streams;
  const U8 = win.Uint8Array, TransformStream = win.TransformStream;
  const tag = (C, name) => Object.defineProperty(C.prototype, Symbol.toStringTag, { value: name, configurable: true });

  // The state of a stream in Rust. A TypeError: the format is not one of the three formats.
  const codec = (compress, format) => {
    format = str(format);
    const state = $.codec(compress, format);
    if (state === null) throw new TypeError(`'${format}' is not a compression format: the formats are 'deflate', 'deflate-raw', and 'gzip'`);
    return state;
  };
  const bytesOf = (chunk) => {
    const buffer = bufferOf(chunk);
    if (buffer === null) throw new TypeError('A chunk is not a buffer or a view of a buffer');
    return buffer;
  };

  class CompressionStream {
    #t;
    constructor(format) {
      const state = codec(true, format);
      const put = (controller, out) => { if (out.byteLength > 0) controller.enqueue(new U8(out)); };
      // The transformer has no prototype: the constructor of the stream reads its members as a dictionary of a script.
      this.#t = new TransformStream({
        __proto__: null,
        transform(chunk, controller) { put(controller, $.compress(state, bytesOf(chunk))); },
        flush(controller) { put(controller, $.compressEnd(state)); },
      });
    }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
  }
  tag(CompressionStream, 'CompressionStream');
  expose('CompressionStream', CompressionStream);

  class DecompressionStream {
    #t;
    constructor(format) {
      const state = codec(false, format);
      // Gives the data that the decompressor can make from its input. One call of Rust gives at most 64 KiB.
      // Before it gives a part to the readable side, the function waits until that side wants a chunk. Thus a
      // small input that makes much data does not fill the memory: the data is made when a reader takes it.
      const drain = async (controller) => {
        for (;;) {
          const out = $.decompressPull(state);
          if (out === null) return;
          if (out.byteLength === 0) continue;
          const wait = wanted(controller);
          if (wait !== null) await wait;
          controller.enqueue(new U8(out));
        }
      };
      this.#t = new TransformStream({
        __proto__: null,
        transform(chunk, controller) {
          $.decompressPush(state, bytesOf(chunk));
          return drain(controller);
        },
        // An error: the compressed data ended before the end of the stream.
        flush(controller) { return drain(controller).then(() => { $.decompressEnd(state); }); },
      });
    }
    get readable() { return this.#t.readable; }
    get writable() { return this.#t.writable; }
  }
  tag(DecompressionStream, 'DecompressionStream');
  expose('DecompressionStream', DecompressionStream);
})
