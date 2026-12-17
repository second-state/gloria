// The compression function of SHA-256 over 1 MiB (16 times the same 64 KiB). The module is the output of crates/gloria-js/tests/wasm/wat.js for this text:
//
// (module
//   (memory (export "memory") 2)
//   (data (i32.const 0) "\98\2f\8a\42\91\44\37\71\cf\fb\c0\b5\a5\db\b5\e9\5b\c2\56\39\f1\11\f1\59\a4\82\3f\92\d5\5e\1c\ab\98\aa\07\d8\01\5b\83\12\be\85\31\24\c3\7d\0c\55\74\5d\be\72\fe\b1\de\80\a7\06\dc\9b\74\f1\9b\c1\c1\69\9b\e4\86\47\be\ef\c6\9d\c1\0f\cc\a1\0c\24\6f\2c\e9\2d\aa\84\74\4a\dc\a9\b0\5c\da\88\f9\76\52\51\3e\98\6d\c6\31\a8\c8\27\03\b0\c7\7f\59\bf\f3\0b\e0\c6\47\91\a7\d5\51\63\ca\06\67\29\29\14\85\0a\b7\27\38\21\1b\2e\fc\6d\2c\4d\13\0d\38\53\54\73\0a\65\bb\0a\6a\76\2e\c9\c2\81\85\2c\72\92\a1\e8\bf\a2\4b\66\1a\a8\70\8b\4b\c2\a3\51\6c\c7\19\e8\92\d1\24\06\99\d6\85\35\0e\f4\70\a0\6a\10\16\c1\a4\19\08\6c\37\1e\4c\77\48\27\b5\bc\b0\34\b3\0c\1c\39\4a\aa\d8\4e\4f\ca\9c\5b\f3\6f\2e\68\ee\82\8f\74\6f\63\a5\78\14\78\c8\84\08\02\c7\8c\fa\ff\be\90\eb\6c\50\a4\f7\a3\f9\be\f2\78\71\c6")
//   (data (i32.const 512) "\67\e6\09\6a\85\ae\67\bb\72\f3\6e\3c\3a\f5\4f\a5\7f\52\0e\51\8c\68\05\9b\ab\d9\83\1f\19\cd\e0\5b")
//   (func $block (param $at i32)
//     (local $a i32) (local $b i32) (local $c i32) (local $d i32) (local $e i32) (local $f i32) (local $g i32) (local $h i32) (local $i i32) (local $x i32) (local $y i32)
//     (loop $copy
//       (i32.store offset=256 (local.get $i) (i32.load (i32.add (local.get $at) (local.get $i))))
//       (br_if $copy (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 4))) (i32.const 64))))
//     (loop $extend
//       (local.set $x (i32.load offset=196 (local.get $i)))
//       (local.set $y (i32.load offset=248 (local.get $i)))
//       (i32.store offset=256 (local.get $i) (i32.add (i32.add (i32.load offset=192 (local.get $i)) (i32.load offset=228 (local.get $i)))
//         (i32.add
//           (i32.xor (i32.xor (i32.rotr (local.get $x) (i32.const 7)) (i32.rotr (local.get $x) (i32.const 18))) (i32.shr_u (local.get $x) (i32.const 3)))
//           (i32.xor (i32.xor (i32.rotr (local.get $y) (i32.const 17)) (i32.rotr (local.get $y) (i32.const 19))) (i32.shr_u (local.get $y) (i32.const 10))))))
//       (br_if $extend (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 4))) (i32.const 256))))
//     (local.set $a (i32.load offset=512 (i32.const 0))) (local.set $b (i32.load offset=516 (i32.const 0)))
//     (local.set $c (i32.load offset=520 (i32.const 0))) (local.set $d (i32.load offset=524 (i32.const 0)))
//     (local.set $e (i32.load offset=528 (i32.const 0))) (local.set $f (i32.load offset=532 (i32.const 0)))
//     (local.set $g (i32.load offset=536 (i32.const 0))) (local.set $h (i32.load offset=540 (i32.const 0)))
//     (local.set $i (i32.const 0))
//     (loop $round
//       (local.set $x (i32.add (i32.add (i32.add (local.get $h) (i32.load (local.get $i))) (i32.load offset=256 (local.get $i))) (i32.add
//         (i32.xor (i32.xor (i32.rotr (local.get $e) (i32.const 6)) (i32.rotr (local.get $e) (i32.const 11))) (i32.rotr (local.get $e) (i32.const 25)))
//         (i32.xor (i32.and (local.get $e) (local.get $f)) (i32.and (i32.xor (local.get $e) (i32.const -1)) (local.get $g))))))
//       (local.set $y (i32.add
//         (i32.xor (i32.xor (i32.rotr (local.get $a) (i32.const 2)) (i32.rotr (local.get $a) (i32.const 13))) (i32.rotr (local.get $a) (i32.const 22)))
//         (i32.xor (i32.xor (i32.and (local.get $a) (local.get $b)) (i32.and (local.get $a) (local.get $c))) (i32.and (local.get $b) (local.get $c)))))
//       (local.set $h (local.get $g)) (local.set $g (local.get $f)) (local.set $f (local.get $e))
//       (local.set $e (i32.add (local.get $d) (local.get $x)))
//       (local.set $d (local.get $c)) (local.set $c (local.get $b)) (local.set $b (local.get $a))
//       (local.set $a (i32.add (local.get $x) (local.get $y)))
//       (br_if $round (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 4))) (i32.const 256))))
//     (i32.store offset=512 (i32.const 0) (i32.add (i32.load offset=512 (i32.const 0)) (local.get $a)))
//     (i32.store offset=516 (i32.const 0) (i32.add (i32.load offset=516 (i32.const 0)) (local.get $b)))
//     (i32.store offset=520 (i32.const 0) (i32.add (i32.load offset=520 (i32.const 0)) (local.get $c)))
//     (i32.store offset=524 (i32.const 0) (i32.add (i32.load offset=524 (i32.const 0)) (local.get $d)))
//     (i32.store offset=528 (i32.const 0) (i32.add (i32.load offset=528 (i32.const 0)) (local.get $e)))
//     (i32.store offset=532 (i32.const 0) (i32.add (i32.load offset=532 (i32.const 0)) (local.get $f)))
//     (i32.store offset=536 (i32.const 0) (i32.add (i32.load offset=536 (i32.const 0)) (local.get $g)))
//     (i32.store offset=540 (i32.const 0) (i32.add (i32.load offset=540 (i32.const 0)) (local.get $h))))
//   (func (export "run") (param $times i32) (result i32) (local $at i32)
//     (loop $again
//       (local.set $at (i32.const 65536))
//       (loop $next
//         (call $block (local.get $at))
//         (br_if $next (i32.lt_u (local.tee $at (i32.add (local.get $at) (i32.const 64))) (i32.const 131072))))
//       (br_if $again (local.tee $times (i32.sub (local.get $times) (i32.const 1)))))
//     (i32.load offset=512 (i32.const 0))))
const hex = [
  '0061736d01000000010a0260017f0060017f017f03030200010503010002071002066d656d6f727902000372756e00010a8c0402d6030b017f017f',
  '017f017f017f017f017f017f017f017f017f03402009200020096a28020036028002200941046a220941c000490d000b034020092802c401210a20',
  '092802f801210b200920092802c00120092802e4016a200a410778200a41127873200a41037673200b411178200b41137873200b410a76736a6a36',
  '028002200941046a2209418002490d000b410028028004210141002802840421024100280288042103410028028c04210441002802900421054100',
  '2802940421064100280298042107410028029c042108410021090340200820092802006a2009280280026a20054106782005410b78732005411978',
  '7320052006712005417f73200771736a6a210a20014102782001410d787320014116787320012002712001200371732002200371736a210b200721',
  '0820062107200521062004200a6a2105200321042002210320012102200a200b6a2101200941046a2209418002490d000b41004100280280042001',
  '6a36028004410041002802840420026a36028404410041002802880420036a360288044100410028028c0420046a36028c04410041002802900420',
  '056a36029004410041002802940420066a36029404410041002802980420076a360298044100410028029c0420086a36029c040b3201017f034041',
  '8080042101034020011000200141c0006a220141808008490d000b200041016b22000d000b4100280280040b0bad02020041000b8002982f8a4291',
  '443771cffbc0b5a5dbb5e95bc25639f111f159a4823f92d55e1cab98aa07d8015b8312be853124c37d0c55745dbe72feb1de80a706dc9b74f19bc1',
  'c1699be48647beefc69dc10fcca10c246f2ce92daa84744adca9b05cda88f97652513e986dc631a8c82703b0c77f59bff30be0c64791a7d55163ca',
  '0667292914850ab72738211b2efc6d2c4d130d385354730a65bb0a6a762ec9c281852c7292a1e8bfa24b661aa8708b4bc2a3516cc719e892d12406',
  '99d685350ef470a06a1016c1a419086c371e4c774827b5bcb034b30c1c394aaad84e4fca9c5bf36f2e68ee828f746f63a5781478c8840802c78cfa',
  'ffbe90eb6c50a4f7a3f9bef27871c6004180040b2067e6096a85ae67bb72f36e3c3af54fa57f520e518c68059babd9831f19cde05b',
].join('');
const bytes = new Uint8Array(hex.length / 2).map((_, i) => parseInt(hex.slice(2 * i, 2 * i + 2), 16));
const instance = new WebAssembly.Instance(new WebAssembly.Module(bytes));
new Uint32Array(instance.exports.memory.buffer, 65536, 16384).forEach((_, i, a) => { a[i] = i * 7; });
instance.exports.run(16);
