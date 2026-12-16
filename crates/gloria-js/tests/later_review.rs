//! Attack tests of an independent review of the functions that the engine makes at the first read
//! (docs/js-engine-design.md, section 3, "Later functions").

use gloria_js::Engine;

const HOST: &str = "(function () {
  'use strict';
  class Thing {
    #v = 1;
    constructor(v) { this.#v = v; }
    get v() { return this.#v; }
    set v(x) { this.#v = x; }
    add(n, m) { return this.#v + n; }
    *each() { yield this.#v; yield 10; }
    async *far() { yield this.#v; }
    static make(v) { return new this(v); }
  }
  class More extends Thing { add(n) { return super.add(n) * 2; } }
  for (const [name, value] of Object.entries({ Thing, More })) Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
  globalThis.trusted = (t) => { let sum = 0; for (const x of t.each()) sum += x; return sum; };
  globalThis.trustedFar = (t) => t.far().next();
})();";

fn bindings(e: &mut Engine) {
    let vm = e.vm();
    vm.eval_shared_trusted_script(HOST).map_err(|_| "the script failed").unwrap();
    vm.guard_realm();
}

fn engine() -> Engine {
    let mut e = Engine::new();
    bindings(&mut e);
    e
}

fn run(e: &mut Engine, script: &str) -> String {
    e.eval_script(script).unwrap_or_else(|error| panic!("{script}: {error:?}"))
}

/// The object `prototype` of a generator method is an object of the bindings: the trusted code reads `next` from it.
#[test]
fn the_prototype_of_a_later_generator_is_guarded() {
    let attacks = [
        "Thing.prototype.each.prototype.next = () => { got++; return { done: true }; };",
        "Object.defineProperty(Thing.prototype.each.prototype, Symbol.iterator, { value() { got++; return [].values(); } });",
        "Object.setPrototypeOf(Thing.prototype.each.prototype, { [Symbol.iterator]() { got++; return [].values(); } });",
        "Thing.prototype.each.prototype = { [Symbol.iterator]() { got++; return [].values(); } };",
        "Thing.prototype.far.prototype.next = () => { got++; return 0; };",
        "trusted(new Thing(3)); Thing.prototype.each.prototype.next = () => { got++; return { done: true }; };",
    ];
    for attack in attacks {
        let mut e = engine();
        run(&mut e, "var got = 0;");
        run(&mut e, attack);
        assert_eq!(run(&mut e, "const sum = trusted(new Thing(3)); trustedFar(new Thing(3)); sum + ' ' + got"), "13 0", "{attack}");
    }
}

/// A script can calculate the keys of an object that have one place in its hash table. The table then uses another
/// hash function. Before the fix, one function was there, and 50000 such keys needed 7 seconds.
#[test]
fn keys_with_one_place_in_the_table_are_not_slow() {
    let hash = |key: u32| (0x517c_c1b7_2722_0a95u64.rotate_left(5) ^ key as u64).wrapping_mul(0x517c_c1b7_2722_0a95).rotate_left(26);
    let mixed = |key: u32, factor: u64| (hash(key).wrapping_mul(factor) as u32 as u64) ^ (hash(key).wrapping_mul(factor) >> 32);
    let list = |place: &dyn Fn(u32) -> u64| (1 << 24..u32::MAX).filter(|key| place(*key) & 0x1_ffff < 8).take(50_000).map(|key| key.to_string()).collect::<Vec<_>>().join(",");
    // The keys of the function before the fix, and the keys of the first two functions of now.
    for (name, text) in [("old", list(&|key| hash(key))), ("first", list(&|key| mixed(key, 1))), ("second", list(&|key| mixed(key, 0x9e37_79b9_7f4a_7c15)))] {
        let mut e = engine();
        run(&mut e, &format!("var {name} = [{text}]; 0"));
        // The other keys make the table use its second function.
        run(&mut e, &format!("var more = [{}]; 0", if name == "second" { list(&|key| mixed(key, 1)) } else { String::new() }));
        let start = std::time::Instant::now();
        run(&mut e, &format!("var o = {{}}; for (const k of {name}) o[k] = 1; for (const k of more) o[k] = 1; 0"));
        println!("{name} {:?}", start.elapsed());
        assert!(std::env::var_os("GLORIA_GC_STRESS").is_some() || start.elapsed().as_secs() < if cfg!(debug_assertions) { 60 } else { 3 }, "{name}: {:?}", start.elapsed());
    }
}
