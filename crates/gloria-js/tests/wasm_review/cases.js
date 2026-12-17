// 1 an import grows the memory in the middle of a function
var x = instance(`(module (func $g (import "m" "g")) (memory (export "mem") 1)
  (func (export "f") (result i32) (i32.store (i32.const 65532) (i32.const 7)) (call $g) (i32.store (i32.const 131068) (i32.const 9)) (i32.add (i32.load (i32.const 65532)) (i32.load (i32.const 131068)))))`,
  { m: { g: () => x.mem.grow(1) } }); [x.f(), x.mem.buffer.byteLength].join()
====
// 2 an import calls the function again, and the inner call grows the memory
var depth = 0; var y = instance(`(module (func $g (import "m" "g")) (memory (export "mem") 1 10)
  (func (export "f") (param i32) (result i32) (if (local.get 0) (then (call $g))) (drop (memory.grow (i32.const 1))) (i32.store (i32.sub (i32.mul (memory.size) (i32.const 65536)) (i32.const 4)) (memory.size)) (memory.size)))`,
  { m: { g: () => { if (depth++ < 5) y.f(1); } } }); [y.f(1), y.mem.buffer.byteLength, new Int32Array(y.mem.buffer).at(-1)].join()
====
// 3 an import throws; the memory stays
var z = instance(`(module (func $g (import "m" "g")) (memory (export "mem") 1) (func (export "f") (i32.store (i32.const 0) (i32.const 5)) (call $g) (i32.store (i32.const 0) (i32.const 6))))`,
  { m: { g: () => { throw new Error('boom'); } } }); [error(z.f), new Int32Array(z.mem.buffer)[0]].join()
====
// 4 getters on the import object
var order = []; var imports = { get m() { order.push('m'); return { get f() { order.push('f'); return () => 3; }, get t() { order.push('t'); return new WebAssembly.Table({ element: 'anyfunc', initial: 1 }); } }; } };
var w = instance(`(module (func $f (import "m" "f") (result i32)) (table (import "m" "t") 1 funcref) (func (export "g") (result i32) (call $f)))`, imports); [w.g(), order.join(' ')].join()
====
// 5 deep recursion from wasm to JS to wasm
var r = instance(`(module (func $g (import "m" "g") (param i32) (result i32)) (func (export "f") (param i32) (result i32) (call $g (i32.add (local.get 0) (i32.const 1)))))`, { m: { g: n => r.f(n) } });
error(() => r.f(0)).split(':')[0]
====
// 6 deep recursion in wasm only
var q = instance(`(module (func $f (export "f") (param i32) (result i32) (i32.add (call $f (local.get 0)) (i32.const 1))))`); error(() => q.f(0)).split(":")[0]
====
// 7 a tail call to a JS function
var tc = instance(`(module (func $g (import "m" "g") (param i32) (result i32)) (func (export "f") (param i32) (result i32) (return_call $g (i32.add (local.get 0) (i32.const 1)))))`, { m: { g: n => n * 2 } }); tc.f(4)
====
// 8 a table of another instance with the function of a third
var a = instance(`(module (table (export "t") 2 funcref) (func (export "call") (param i32) (result i32) (call_indirect (result i32) (local.get 0))))`);
var b = instance(`(module (func (export "seven") (result i32) (i32.const 7)) (func (export "wrong") (param i32) (result i32) (local.get 0)))`);
a.t.set(0, b.seven); a.t.set(1, b.wrong); [a.call(0), error(() => a.call(1)), error(() => a.call(2)), error(() => a.t.set(0, () => 1))].join(';')
====
// 9 WebAssembly.Exception with an externref payload, and a catch in wasm
var tag = new WebAssembly.Tag({ parameters: ['externref', 'i32'] });
var obj = { k: 1 }; var ex = new WebAssembly.Exception(tag, [obj, 42]);
var c = instance(`(module (tag $t (import "m" "tag") (param externref i32)) (func $g (import "m" "g")) (func (export "f") (result externref)
  (block $h (result externref i32) (try_table (catch $t $h) (call $g)) (return (ref.null extern))) (drop)))`, { m: { tag, g: () => { throw ex; } } });
gc(); [c.f() === obj, ex.getArg(tag, 1), ex.is(tag)].join()
====
// 10 JSTag: wasm catches a JS error and throws it again
var jt = WebAssembly.JSTag; var thrown = new TypeError('x');
var d = instance(`(module (tag $t (import "m" "jt") (param externref)) (func $g (import "m" "g")) (func (export "f") (result externref)
  (block $h (result externref) (try_table (catch $t $h) (call $g)) (return (ref.null extern)))))`, { m: { jt, g: () => { throw thrown; } } });
[d.f() === thrown].join()
====
// 11 catch_all_ref and throw_ref of a JS error keep the value
var thrown2 = { v: 1 };
var e2 = instance(`(module (func $g (import "m" "g")) (func (export "f")
  (throw_ref (block $h (result exnref) (try_table (catch_all_ref $h) (call $g)) (return)))))`, { m: { g: () => { throw thrown2; } } });
var got2; try { e2.f(); } catch (e) { got2 = e; } got2 === thrown2
====
// 12 a mutable global: a script and wasm see the same value during a call
var gl = new WebAssembly.Global({ value: 'i64', mutable: true }, 5n);
var f2 = instance(`(module (global $g (import "m" "gl") (mut i64)) (func $h (import "m" "h")) (func (export "f") (result i64) (global.set $g (i64.const 9)) (call $h) (global.get $g)))`, { m: { gl, h: () => { gl.value = gl.value + 1n; } } });
[f2.f(), gl.value].join()
====
// 13 Memory.grow from JS while the buffer is in a view
var mem = new WebAssembly.Memory({ initial: 1, maximum: 3 }); var view = new Uint8Array(mem.buffer); mem.grow(1);
[view.length, mem.buffer.byteLength, error(() => mem.buffer.transfer()).split(':')[0]].join()
====
// 14 a table grows with a function from an import
var t3 = new WebAssembly.Table({ element: 'anyfunc', initial: 0, maximum: 3 });
[t3.grow(2, b.seven), t3.get(1) === b.seven, error(() => t3.grow(5)).split(':')[0], t3.length].join()
====
// 15 an exported function of an instance that a getter makes during the instantiation of the same module
var mod = new WebAssembly.Module(wat(`(module (func $f (import "m" "f") (result i32)) (func (export "g") (result i32) (i32.add (call $f) (i32.const 1))))`));
var level = 0; var imp = { m: { get f() { if (level++ < 3) { var inner = new WebAssembly.Instance(mod, imp).exports.g; return inner; } return () => 100; } } };
new WebAssembly.Instance(mod, imp).exports.g()

====
// 16 the types of imports must match
var gi = new WebAssembly.Global({ value: 'i64', mutable: true }, 5n), ge = new WebAssembly.Global({ value: 'externref', mutable: true }, {});
var te = new WebAssembly.Table({ element: 'externref', initial: 1 }), tf = new WebAssembly.Table({ element: 'anyfunc', initial: 1 });
var tg = new WebAssembly.Tag({ parameters: ['i64'] });
[error(() => instance(`(module (global (import "m" "g") (mut externref)))`, { m: { g: gi } })).split(':')[0],
 error(() => instance(`(module (global (import "m" "g") (mut i64)))`, { m: { g: ge } })).split(':')[0],
 error(() => instance(`(module (global (import "m" "g") i64))`, { m: { g: gi } })).split(':')[0],
 error(() => instance(`(module (global (import "m" "g") (mut funcref)))`, { m: { g: ge } })).split(':')[0],
 error(() => instance(`(module (table (import "m" "t") 1 funcref))`, { m: { t: te } })).split(':')[0],
 error(() => instance(`(module (table (import "m" "t") 1 externref))`, { m: { t: tf } })).split(':')[0],
 error(() => instance(`(module (tag (import "m" "t") (param i32)))`, { m: { t: tg } })).split(':')[0],
 error(() => instance(`(module (tag (import "m" "t") (param externref)))`, { m: { t: tg } })).split(':')[0]].join()
====
// 17 a global of a funcref from another instance, and a table of externref with any value
var src = instance(`(module (func (export "five") (result i32) (i32.const 5)))`);
var gf = new WebAssembly.Global({ value: 'anyfunc', mutable: true }, null); gf.value = src.five;
var user = instance(`(module (global $g (import "m" "g") (mut funcref)) (table 1 funcref) (func (export "go") (result i32) (table.set (i32.const 0) (global.get $g)) (call_indirect (result i32) (i32.const 0))))`, { m: { g: gf } });
var tx = new WebAssembly.Table({ element: 'externref', initial: 3 }, 7); tx.set(1, 1.5); tx.set(2, -0);
[user.go(), error(() => { gf.value = () => 1; }).split(':')[0], tx.get(0), tx.get(1), Object.is(tx.get(2), -0), error(() => tx.get(3)).split(":")[0]].join()
====
// 18 a resizable buffer of a memory: a script resizes it only in whole pages, and never to a smaller size
var rm = new WebAssembly.Memory({ initial: 1, maximum: 4 }); var rb = rm.toResizableBuffer();
[rb.resizable, rb.maxByteLength, error(() => rb.resize(65536 + 1)).split(':')[0], error(() => rb.resize(0)).split(':')[0], error(() => rb.resize(65536 * 5)).split(':')[0],
 (rb.resize(65536 * 2), rm.buffer === rb), rm.buffer.byteLength, error(() => rb.transfer()).split(':')[0], (rm.grow(1), rb.byteLength), rm.toFixedLengthBuffer().byteLength, rb.detached].join()
====
// 19 a resizable buffer during a call: an import resizes it, and the code reads the new size
var rm2 = new WebAssembly.Memory({ initial: 1, maximum: 4 });
var rx = instance(`(module (memory (import "m" "mem") 1 4) (func $h (import "m" "h")) (func (export "f") (result i32) (call $h) (i32.store (i32.const 131068) (i32.const 3)) (memory.size)))`, { m: { mem: rm2, h: () => rm2.toResizableBuffer().resize(65536 * 2) } });
[rx.f(), new Int32Array(rm2.buffer).at(-1), rm2.buffer.resizable].join()