// Recursive calls. The module is the output of crates/gloria-js/tests/wasm/wat.js for this text:
//
// (module
//   (func $fib (export "run") (param $n i32) (result i32)
//     (if (result i32) (i32.lt_s (local.get $n) (i32.const 2))
//       (then (local.get $n))
//       (else (i32.add (call $fib (i32.sub (local.get $n) (i32.const 1))) (call $fib (i32.sub (local.get $n) (i32.const 2))))))))
const hex = [
  '0061736d0100000001060160017f017f030201000707010372756e00000a1e011c002000410248047f200005200041016b1000200041026b10006a',
  '0b0b',
].join('');
const bytes = new Uint8Array(hex.length / 2).map((_, i) => parseInt(hex.slice(2 * i, 2 * i + 2), 16));
const instance = new WebAssembly.Instance(new WebAssembly.Module(bytes));
instance.exports.run(30);
