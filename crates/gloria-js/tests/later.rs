//! The functions that the engine makes at the first read (docs/js-engine-design.md, section 3, "Later functions").

use gloria_js::heap::{ENUMERABLE, WEC};
use gloria_js::{Engine, Value, Vm};

const HOST: &str = "const all = [];
(function (far) {
  'use strict';
  let near = 10;
  class Thing {
    #v = 1;
    constructor(v) { this.#v = v; }
    get v() { return this.#v; }
    set v(x) { this.#v = x; }
    add(n, m) { return this.#v + n + near + far; }
    async later() { return this.#v; }
    *each() { yield this.#v; yield near; }
    [Symbol.iterator]() { return this.each(); }
    static make(v) { return new this(v); }
    static get kind() { return 'thing'; }
  }
  class More extends Thing {
    add(n) { return super.add(n) * 2; }
    static make(v) { return super.make(v + 1); }
  }
  const part = (tag) => class { tag() { return tag; } };
  const [A, B] = [part('a'), part('b')];
  const mixin = { plain(x) { return [this.v, x, near].join(); }, get half() { return this.v / 2; }, set half(h) { this.v = h * 2; }, field: 3, [Symbol.for('s')]() { return 's'; } };
  $move(Thing.prototype, mixin);
  $keyed(Thing.prototype);
  for (const [name, value] of Object.entries({ Thing, More, A, B })) Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
  globalThis.trustedAdd = (t) => t.add(1);
  globalThis.trustedName = () => Thing.prototype.add === Object.getOwnPropertyDescriptor(Thing.prototype, 'add').value;
  globalThis.bump = () => { near++; };
})(100);";

fn move_members(vm: &mut Vm, _: Value, args: &[Value]) -> Result<Value, Value> {
    vm.move_members(args[0].as_obj().unwrap(), args[1].as_obj().unwrap());
    Ok(Value::UNDEFINED)
}

fn read(vm: &mut Vm, _: Value, _: &[Value]) -> Result<Value, Value> {
    let d = vm.callee_data();
    assert_eq!(d[0].as_int(), Some(5));
    Ok(d[1])
}

fn write(vm: &mut Vm, this: Value, args: &[Value]) -> Result<Value, Value> {
    let d = vm.callee_data();
    let key = vm.key("wrote");
    vm.put(this, key, d[1], true)?;
    Ok(args[0])
}

fn keyed(vm: &mut Vm, _: Value, args: &[Value]) -> Result<Value, Value> {
    let names = [(vm.key("red"), true), (vm.key("green"), true), (vm.key("blue"), false)];
    vm.keyed_accessors(args[0].as_obj().unwrap(), &names, read, write, Value::int(5));
    Ok(Value::UNDEFINED)
}

fn bindings(e: &mut Engine) {
    let vm = e.vm();
    let global = vm.realm.global;
    vm.method(global, "$move", 2, move_members);
    vm.method(global, "$keyed", 1, keyed);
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

/// The attributes of a property and the function in it.
const SHOW: &str = "var show = (o, k) => { const d = Reflect.getOwnPropertyDescriptor(o, k), f = d.value || d.get;
  return [(d.writable ? 'w' : '') + (d.enumerable ? 'e' : '') + (d.configurable ? 'c' : ''), f.name, f.length, d.set ? d.set.name + d.set.length : ''].join(' '); };";

#[test]
fn a_member_of_the_bindings_is_a_usual_function() {
    let mut e = engine();
    run(&mut e, SHOW);
    let show = |e: &mut Engine, what: &str| run(e, &format!("show({what})"));
    assert_eq!(show(&mut e, "Thing.prototype, 'add'"), "wec add 2 ");
    assert_eq!(show(&mut e, "Thing.prototype, 'v'"), "ec get v 0 set v1");
    assert_eq!(show(&mut e, "Thing.prototype, Symbol.iterator"), "wc [Symbol.iterator] 0 ");
    assert_eq!(show(&mut e, "Thing.prototype, 'constructor'"), "wc Thing 1 ");
    assert_eq!(show(&mut e, "Thing, 'make'"), "wec make 1 ");
    assert_eq!(show(&mut e, "Thing, 'kind'"), "ec get kind 0 ");
    assert_eq!(show(&mut e, "Thing.prototype, 'plain'"), "wec plain 1 ");
    assert_eq!(show(&mut e, "Thing.prototype, 'half'"), "ec get half 0 set half1");
    assert_eq!(show(&mut e, "Thing.prototype, Symbol.for('s')"), "wc [s] 0 ");
    assert_eq!(show(&mut e, "Thing.prototype, 'red'"), "ec get red 0 set red1");
    assert_eq!(show(&mut e, "Thing.prototype, 'blue'"), "ec get blue 0 ");
    assert_eq!(show(&mut e, "Array.prototype, 'map'"), "wc map 1 ");
    assert_eq!(show(&mut e, "Map.prototype, 'size'"), "c get size 0 ");
    assert_eq!(show(&mut e, "RegExp, Symbol.species"), "c get [Symbol.species] 0 ");
    assert_eq!(run(&mut e, "Object.keys(Thing.prototype).join()"), "v,add,later,each,plain,half,field,red,green,blue");
}

#[test]
fn a_member_works_and_has_one_identity() {
    let mut e = engine();
    assert_eq!(run(&mut e, "var t = new Thing(3), m = More.make(4); [t.add(1), m.add(1), m.v, t.plain(7), t.half, [...t].join(), Thing.kind].join('|')"), "114|232|5|3,7,10|1.5|3,10|thing");
    assert_eq!(run(&mut e, "bump(); t.half = 8; t.v = t.v + 1; [t.add(1), t.v, t.red, t.blue, (t.green = 1, t.wrote)].join()"), "129,17,red,blue,green");
    assert_eq!(run(&mut e, "[t.add === Thing.prototype.add, m.add === t.add, trustedName(), new A().tag(), new B().tag(), A.prototype.tag === B.prototype.tag].join()"), "true,false,true,a,b,false");
    // The caches read the function in a loop.
    assert_eq!(run(&mut e, "var set = new Set(); for (var i = 0; i < 100; i++) { set.add(t.later).add(t.add).add(Math.hypot).add(t.add.call); } set.size"), "4");
    assert_eq!(run(&mut e, "Object.getPrototypeOf(t.later) === Object.getPrototypeOf(async () => 1) && t.each.prototype !== undefined && !('prototype' in t.add)"), "true");
}

#[test]
fn a_change_of_a_script_before_the_first_read_keeps_the_function_of_the_start() {
    let mut e = engine();
    // The change of another member makes the kept copy. The function is the same one in the two views.
    assert_eq!(run(&mut e, "Thing.prototype.plain = 1; var t = new Thing(3); [trustedAdd(t), trustedName()].join()"), "114,true");
    let mut e = engine();
    assert_eq!(run(&mut e, "Thing.prototype.add = () => 'own'; var t = new Thing(3); [trustedAdd(t), t.add(1), trustedName()].join()"), "114,own,true");
    let mut e = engine();
    assert_eq!(run(&mut e, "delete Thing.prototype.add; var t = new Thing(3); [trustedAdd(t), typeof t.add].join()"), "114,undefined");
    // A script cannot change a function of the bindings for the bindings.
    let mut e = engine();
    assert_eq!(run(&mut e, "Thing.prototype.add.call = () => 'own'; Object.defineProperty(Thing.prototype, 'add', { enumerable: false }); trustedAdd(new Thing(3))"), "114");
}

#[test]
fn each_realm_makes_its_own_functions() {
    let mut e = engine();
    let id = e.vm().create_realm_in(false).map_err(|_| "no realm").unwrap();
    let global = e.vm().realm_global(id).unwrap();
    e.vm().root(Value::obj(global));
    let from = e.vm().enter_realm(id);
    bindings(&mut e);
    e.vm().leave_realm(from);
    let key = e.vm().key("other");
    let here = e.vm().realm_global(0).unwrap();
    e.vm().heap.add_prop(here, key, WEC & !ENUMERABLE, Value::obj(global), Value::UNDEFINED);
    // The first read of a function comes from another realm: the function belongs to the realm of its object.
    assert_eq!(run(&mut e, "[other.Thing.prototype.add, other.Array.prototype.map, Object.getOwnPropertyDescriptor(other.Thing.prototype, 'red').get, other.Thing.prototype.later].map((f, i) => Object.getPrototypeOf(i === 3 ? Object.getPrototypeOf(f) : f) === other.Function.prototype).join()"), "true,true,true,true");
    assert_eq!(run(&mut e, "[other.Thing.prototype.add === Thing.prototype.add, new other.Thing(1).add(1), other.bump(), new other.Thing(1).add(1), new Thing(1).add(1)].join()"), "false,112,,113,112");
}

#[test]
fn a_collection_keeps_what_a_later_function_needs() {
    let mut e = engine();
    e.gc();
    run(&mut e, "var list = []; for (var i = 0; i < 1000; i++) list.push({ i });");
    e.gc();
    assert_eq!(run(&mut e, "var t = new Thing(3); [t.add(1), new A().tag(), t.red, t.half, More.make(1).add(1)].join()"), "114,a,red,1.5,226");
}
