// A loop with i32 loads and stores over 64 KiB of memory. The module is the output of crates/gloria-js/tests/wasm/wat.js for this text:
//
// (module
//   (memory (export "memory") 1)
//   (func (export "run") (param $times i32) (result i32) (local $p i32) (local $sum i32)
//     (loop $again
//       (local.set $p (i32.const 0))
//       (loop $next
//         (i32.store (local.get $p) (local.tee $sum (i32.add (i32.mul (local.get $sum) (i32.const 31)) (i32.xor (i32.load (local.get $p)) (local.get $p)))))
//         (br_if $next (i32.lt_u (local.tee $p (i32.add (local.get $p) (i32.const 4))) (i32.const 65536))))
//       (br_if $again (local.tee $times (i32.sub (local.get $times) (i32.const 1)))))
//     (local.get $sum)))
const hex = [
  '0061736d0100000001060160017f017f030201000503010001071002066d656d6f727902000372756e00000a40013e02017f017f03404100210103',
  '4020012002411f6c20012802002001736a2202360200200141046a220141808004490d000b200041016b22000d000b20020b',
].join('');
const bytes = new Uint8Array(hex.length / 2).map((_, i) => parseInt(hex.slice(2 * i, 2 * i + 2), 16));
const instance = new WebAssembly.Instance(new WebAssembly.Module(bytes));
instance.exports.run(100);
