//! The code of the static texts of a host from its build (docs/js-engine-design.md, section 2c, "The code from the
//! build").

use gloria_js::{snapshot, Engine, Value, Vm};

/// A text with each kind of constant and function: numbers, BigInt and regular expression literals, templates,
/// classes with private names, generators, async functions, functions that compile at their first call, and a
/// function that is not strict (it compiles at once).
static TEXT: &str = r#"(function () {
'use strict';
const list = {};
let count = 0;
const bump = (by = 1) => { count += by; return `the count is ${count} and ${0.5 + 1e300}`; };
list.big = () => { return [12345678901234567890123456789n * 3n, 0n, 0xffn].join(); };
list.words = () => { const re = /(?<w>[a-z]+)-(\d+)/giu; return 'ab-12 cd-34'.replace(re, '$<w>$2') + /x*/y.flags; };
list.tag = () => { const t = (s, ...v) => s.raw.join('|') + v.join(); return t`a${1}b\n${2}`; };
list.gen = () => { function* g(n) { for (let i = 0; i < n; i++) yield i * 2; } return [...g(4)].join(); };
list.later = async () => { const v = await Promise.resolve('an awaited value of a function'); return v; };
class Base {
  #secret = 'the private value of the base';
  static #made = 0;
  constructor(x) { this.x = x; Base.#made++; }
  get secret() { return [this.#secret, Base.#made > 0, #secret in this].join(); }
  static make(x) { return new this(x).describe(); }
  describe() { return `${this.x} in the base`; }
}
class Derived extends Base {
  describe() { const up = () => { return super.describe() + ' and in the derived class'; }; return up(); }
}
list.classes = () => [new Base(1).secret, Derived.make(2), count, bump(), bump(2)].join(';');
globalThis.list = list;
globalThis.sloppy = function () { return typeof this + ' is the type of this in a function that is not strict'; };
})"#;

/// A second text, so that the snapshot has more than one.
static OTHER: &str = "(function () { 'use strict'; globalThis.other = (a, b) => { return a + b + ' is the sum of the two values'; }; })";

/// A text with a direct `eval`: the snapshot does not have it.
static EVAL: &str = "(function () { 'use strict'; globalThis.evaluate = function (s) { return eval(s); }; })";

/// The text `OTHER` with one other character.
static CHANGED: &str = "(function () { 'use strict'; globalThis.other = (a, b) => { return a + b + ' is the sum of the two valueS'; }; })";

const CALLS: &[&str] = &["list.big()", "list.words()", "list.tag()", "list.gen()", "list.classes()", "sloppy()", "other(1, 2)"];

/// Load the texts in a new engine, with or without the snapshot `data`, and give the results of `CALLS`.
fn results(data: Option<&'static [u8]>) -> Vec<String> {
    let mut e = Engine::new();
    if let Some(d) = data {
        e.vm().set_code_snapshot(d);
    }
    for text in [TEXT, OTHER] {
        let f = e.vm().eval_shared_trusted_script(text).map_err(|_| "the load failed").unwrap();
        e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
    }
    let mut out: Vec<String> = CALLS.iter().map(|c| e.eval_script(c).unwrap_or_else(|error| panic!("{c}: {error:?}"))).collect();
    e.eval_script("list.later().then((v) => { globalThis.done = v; }); 0").unwrap();
    e.run_jobs().map_err(|_| "the jobs failed").unwrap();
    out.push(e.eval_script("done").unwrap());
    out
}

fn snapshot_of(texts: &[&'static str]) -> &'static [u8] {
    let (data, errors) = snapshot::encode(texts);
    assert!(errors.is_empty(), "{errors:?}");
    Vec::leak(data)
}

/// Run `f` in a new thread: the table of the thread starts empty.
fn in_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::spawn(f).join().unwrap()
}

#[test]
fn an_engine_decodes_the_code_and_does_not_compile_it() {
    let data = snapshot_of(&[TEXT, OTHER]);
    let compiled = in_thread(|| results(None));
    assert_eq!(compiled[0], "37037036703703703670370370367,0,255");
    let (decoded, compiles, kept) = in_thread(move || {
        let r = results(Some(data));
        (r, Vm::thread_code_compiles(), Vm::has_thread_code(TEXT) && Vm::has_thread_code(OTHER))
    });
    assert_eq!(decoded, compiled);
    assert_eq!(compiles, 0);
    assert!(kept, "the decoded code goes into the table of the thread");
    // Without the snapshot, the first engine of a thread compiles the two texts.
    assert_eq!(in_thread(|| (results(None), Vm::thread_code_compiles()).1), 2);
}

#[test]
fn the_decoded_code_is_the_compile() {
    let data = snapshot_of(&[TEXT, OTHER]);
    in_thread(move || {
        let mut e = Engine::new();
        // This engine interns names in another order than the engine of the build.
        assert_eq!(e.eval_script("var aNameThatOnlyThisEngineHas = 1; [].concat.name").unwrap(), "concat");
        e.vm().set_code_snapshot(data);
        assert!(e.vm().compare_snapshot_code(TEXT).unwrap() > 15);
        assert_eq!(e.vm().compare_snapshot_code(OTHER).unwrap(), 3);
    });
}

/// The encoding does not depend on the numbers of the names in the heap of the build: the code of a text has the
/// same bytes when another text interned names before it.
#[test]
fn the_encoding_does_not_depend_on_the_heap() {
    let one = snapshot_of(&[TEXT, OTHER]);
    let two = in_thread(|| snapshot_of(&[OTHER, TEXT]));
    assert_ne!(one, two, "the index has the other order");
    assert_eq!(one.len(), two.len());
    let mut a = one.to_vec();
    let mut b = two.to_vec();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b);
    assert_eq!(snapshot_of(&[TEXT, OTHER]), one);
}

#[test]
fn a_text_that_the_snapshot_does_not_have_compiles() {
    let (data, errors) = snapshot::encode(&[OTHER, EVAL]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].0, 1);
    assert!(errors[0].1.contains("direct eval"), "{errors:?}");
    let data: &'static [u8] = Vec::leak(data);
    in_thread(move || {
        let mut e = Engine::new();
        e.vm().set_code_snapshot(data);
        // A text with one other character, and a text with a direct eval.
        for text in [CHANGED, EVAL] {
            let f = e.vm().eval_shared_trusted_script(text).map_err(|_| "the load failed").unwrap();
            e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
        }
        assert_eq!(Vm::thread_code_compiles(), 2);
        assert_eq!(e.eval_script("other(1, 2) + evaluate('6 * 7')").unwrap(), "3 is the sum of the two valueS42");
        assert!(e.vm().compare_snapshot_code(CHANGED).is_err());
    });
}

/// Bytes that are not a snapshot of this engine, and a snapshot with a changed byte, give no code: the engine
/// compiles the text.
#[test]
fn bad_bytes_give_a_compile() {
    let data = snapshot_of(&[OTHER]);
    let mut bad: Vec<&'static [u8]> = vec![&[], b"GLORIAJS", &data[..data.len() - 1]];
    // A change of each byte: the head, the index, and the code.
    for i in 0..data.len() {
        let mut d = data.to_vec();
        d[i] ^= 0x20;
        bad.push(Vec::leak(d));
    }
    let count = bad.len();
    let compiles = in_thread(move || {
        for d in bad {
            let mut e = Engine::new();
            e.vm().set_code_snapshot(d);
            assert!(e.vm().compare_snapshot_code(OTHER).is_err());
        }
        // The last engine loads the text: it compiles it, and the code runs.
        let mut e = Engine::new();
        e.vm().set_code_snapshot(Vec::leak(vec![0u8; 64]));
        let f = e.vm().eval_shared_trusted_script(OTHER).map_err(|_| "the load failed").unwrap();
        e.vm().call(f, Value::UNDEFINED, &[]).map_err(|_| "the call failed").unwrap();
        assert_eq!(e.eval_script("other(2, 3)").unwrap(), "5 is the sum of the two values");
        Vm::thread_code_compiles()
    });
    assert!(count > 100);
    assert_eq!(compiles, 1);
}
