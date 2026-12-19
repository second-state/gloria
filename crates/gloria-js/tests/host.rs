//! An example of the interface for host objects: a small tree of nodes, as a browser makes for the DOM.
//! The nodes are in the heap of the engine. The one GC collects a cycle between nodes and JavaScript objects.
//! All tests run with the stress mode of the GC.

use std::cell::Cell;
use std::rc::Rc;

use gloria_js::{Engine, Handle, HostHooks, HostObject, JsResult, ObjId, Prop, PropKey, Tracer, Value, Vm};

/// The state of the host for its native functions.
struct Dom {
    node_proto: Handle,
    list_proto: Handle,
    /// The number of nodes that exist. `Drop` of a node decreases it.
    live: Rc<Cell<usize>>,
    /// Nodes that the host holds outside of the heap, without a handle. The roots hook gives them to the GC.
    held: Vec<Value>,
}

/// The host data of a node. The values refer to other nodes and to functions in the same heap.
struct Node {
    name: String,
    parent: Value,
    children: Vec<Value>,
    listeners: Vec<(String, Value)>,
    live: Rc<Cell<usize>>,
}

impl HostObject for Node {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.parent);
        for c in &self.children {
            tracer.mark(*c);
        }
        for (_, f) in &self.listeners {
            tracer.mark(*f);
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
    }
}

/// A live list of the child nodes of one node. Its elements are properties that the host calculates.
struct NodeList {
    owner: Value,
}

impl HostObject for NodeList {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.owner);
    }
    fn hooks(&self) -> Option<&'static HostHooks> {
        Some(&LIST_HOOKS)
    }
}

static LIST_HOOKS: HostHooks = HostHooks { get_own: Some(list_get_own), set: Some(list_set), own_keys: Some(list_own_keys), ..HostHooks::NONE };

fn list_children(vm: &Vm, list: ObjId) -> Vec<Value> {
    let owner = vm.host_data::<NodeList>(Value::obj(list)).map(|l| l.owner).unwrap_or(Value::UNDEFINED);
    vm.host_data::<Node>(owner).map(|n| n.children.clone()).unwrap_or_default()
}

fn list_get_own(vm: &mut Vm, list: ObjId, key: PropKey) -> Option<Prop> {
    let PropKey::Index(i) = key else { return None };
    let value = *list_children(vm, list).get(i as usize)?;
    // Enumerable and configurable, not writable.
    Some(Prop::Data { value, flags: gloria_js::heap::ENUMERABLE | gloria_js::heap::CONFIGURABLE })
}

fn list_set(_vm: &mut Vm, _list: ObjId, key: PropKey, _value: Value) -> JsResult<Option<bool>> {
    // A write to an index fails. The other keys are ordinary.
    Ok(matches!(key, PropKey::Index(_)).then_some(false))
}

fn list_own_keys(vm: &mut Vm, list: ObjId) -> Vec<PropKey> {
    (0..list_children(vm, list).len() as u32).map(PropKey::Index).collect()
}

fn list_length(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    let list = vm.check_host_this::<NodeList>(this)?;
    Ok(Value::int(list_children(vm, list).len() as i32))
}

fn create_element(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let name = vm.to_rust_string(args.first().copied().unwrap_or(Value::UNDEFINED))?;
    let dom = vm.host_state::<Dom>().expect("the host state");
    let (proto, live) = (vm.handle_value(dom.node_proto), dom.live.clone());
    live.set(live.get() + 1);
    let node = Node { name, parent: Value::NULL, children: Vec::new(), listeners: Vec::new(), live };
    Ok(Value::obj(vm.new_host_object(proto.as_obj().unwrap(), Box::new(node))))
}

fn detach(vm: &mut Vm, child: Value) {
    let parent = vm.host_data::<Node>(child).map(|n| n.parent).unwrap_or(Value::NULL);
    if let Some(p) = vm.host_data_mut::<Node>(parent) {
        p.children.retain(|c| *c != child);
    }
    if let Some(c) = vm.host_data_mut::<Node>(child) {
        c.parent = Value::NULL;
    }
}

fn append_child(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    let child = args.first().copied().unwrap_or(Value::UNDEFINED);
    if vm.host_data::<Node>(child).is_none() {
        return vm.type_err("The argument is not a node");
    }
    detach(vm, child);
    vm.host_data_mut::<Node>(this).unwrap().children.push(child);
    vm.host_data_mut::<Node>(child).unwrap().parent = this;
    Ok(child)
}

fn remove_child(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    let child = args.first().copied().unwrap_or(Value::UNDEFINED);
    if vm.host_data::<Node>(child).map(|n| n.parent) != Some(this) {
        return vm.type_err("The argument is not a child of this node");
    }
    detach(vm, child);
    Ok(child)
}

fn parent_node(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    Ok(vm.host_data::<Node>(this).unwrap().parent)
}

fn node_name(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    let name = vm.host_data::<Node>(this).unwrap().name.clone();
    Ok(vm.str(&name))
}

fn child_nodes(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    let proto = vm.handle_value(vm.host_state::<Dom>().unwrap().list_proto);
    Ok(Value::obj(vm.new_host_object(proto.as_obj().unwrap(), Box::new(NodeList { owner: this }))))
}

fn add_event_listener(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    let kind = vm.to_rust_string(args.first().copied().unwrap_or(Value::UNDEFINED))?;
    let f = args.get(1).copied().unwrap_or(Value::UNDEFINED);
    vm.host_data_mut::<Node>(this).unwrap().listeners.push((kind, f));
    Ok(Value::UNDEFINED)
}

/// Call the listeners of the node. Return the result of the last listener.
fn dispatch_event(vm: &mut Vm, this: Value, args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    let kind = vm.to_rust_string(args.first().copied().unwrap_or(Value::UNDEFINED))?;
    // The function holds the listeners in a Rust vector during the calls. A listener can remove a listener.
    let listeners: Vec<Value> = vm.host_data::<Node>(this).unwrap().listeners.iter().filter(|(k, _)| *k == kind).map(|(_, f)| *f).collect();
    let event = vm.str(&kind);
    let mut result = Value::UNDEFINED;
    for f in listeners {
        result = vm.call(f, this, &[event])?;
    }
    Ok(result)
}

fn remove_listeners(vm: &mut Vm, this: Value, _args: &[Value]) -> JsResult<Value> {
    vm.check_host_this::<Node>(this)?;
    vm.host_data_mut::<Node>(this).unwrap().listeners.clear();
    Ok(Value::UNDEFINED)
}

/// The host records a node in a list of its state. The list is not in the heap.
fn hold(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    vm.host_state_mut::<Dom>().unwrap().held.push(args[0]);
    Ok(Value::UNDEFINED)
}

fn held_roots(vm: &Vm, roots: &mut Vec<Value>) {
    roots.extend(vm.host_state::<Dom>().unwrap().held.iter().copied());
}

/// Make an engine with the host classes. Return the engine and the counter of the live nodes.
fn engine() -> (Engine, Rc<Cell<usize>>) {
    let mut e = Engine::new();
    e.set_gc_stress(1);
    let live = Rc::new(Cell::new(0));
    let vm = e.vm();

    let node_proto = vm.new_object();
    vm.method(node_proto, "appendChild", 1, append_child);
    vm.method(node_proto, "removeChild", 1, remove_child);
    vm.method(node_proto, "addEventListener", 2, add_event_listener);
    vm.method(node_proto, "dispatchEvent", 1, dispatch_event);
    vm.method(node_proto, "removeListeners", 0, remove_listeners);
    vm.accessor(node_proto, "parentNode", parent_node, None);
    vm.accessor(node_proto, "childNodes", child_nodes, None);
    vm.accessor(node_proto, "nodeName", node_name, None);

    let list_proto = vm.new_object();
    vm.accessor(list_proto, "length", list_length, None);

    let document = vm.new_object();
    vm.method(document, "createElement", 1, create_element);
    vm.method(document, "hold", 1, hold);
    let global = vm.realm.global;
    vm.data(global, "document", Value::obj(document), gloria_js::heap::WC);
    vm.data(global, "Node", Value::obj(node_proto), gloria_js::heap::WC);

    let state = Dom { node_proto: vm.root(Value::obj(node_proto)), list_proto: vm.root(Value::obj(list_proto)), live: live.clone(), held: Vec::new() };
    vm.set_host_state(Box::new(state));
    vm.set_roots_hook(held_roots);
    (e, live)
}

fn eval(e: &mut Engine, src: &str) -> String {
    let r = e.eval_script(src).unwrap_or_else(|err| panic!("{src}: {err:?}"));
    e.run_jobs().unwrap();
    r
}

const JUNK: &str = "function junk() { var a = []; for (var i = 0; i < 8; i++) a.push({ i: i, s: 'x' + i }); return a.length; }\n";

#[test]
fn the_tree_stays_and_the_cycle_that_is_not_reachable_goes() {
    let (mut e, live) = engine();
    let src = "var root = document.createElement('root');\n\
        (function () {\n\
            var a = document.createElement('a'), b = document.createElement('b');\n\
            root.appendChild(a); a.appendChild(b);\n\
            // A listener that closes over the two nodes, and a JavaScript object that refers back to a node.\n\
            b.addEventListener('ping', function (ev) { junk(); return ev + ':' + a.nodeName + b.nodeName + (this === b); });\n\
            a.expando = { back: b };\n\
        })();\n\
        (function () {\n\
            // A cycle of nodes, a listener, and JavaScript objects. Nothing refers to it from outside.\n\
            var x = document.createElement('x'), y = document.createElement('y');\n\
            x.appendChild(y);\n\
            y.addEventListener('e', function () { return x; });\n\
            x.self = { x: x, y: y }; y.back = x;\n\
            for (var i = 0; i < 20; i++) document.createElement('tmp' + i).appendChild(document.createElement('leaf'));\n\
        })();\n\
        junk()";
    eval(&mut e, &format!("{JUNK}{src}"));
    e.gc();
    assert_eq!(live.get(), 3);

    // The tree is complete after many collections.
    let src = "var a = root.childNodes[0], b = a.childNodes[0];\n\
        [a.nodeName, b.nodeName, b.parentNode === a, a.parentNode === root, root.parentNode, a.expando.back === b,\n\
         b.dispatchEvent('ping'), root.childNodes.length, b.childNodes.length].join()";
    assert_eq!(eval(&mut e, src), "a,b,true,true,,true,ping:abtrue,1,0");
    e.gc();
    assert_eq!(live.get(), 3);

    // The script lets go of the subtree. `a` and `b` are only in the variables of the last script.
    eval(&mut e, "root.removeChild(root.childNodes[0]); a = b = null; junk()");
    e.gc();
    assert_eq!(live.get(), 1);
}

#[test]
fn a_list_has_properties_that_the_host_calculates() {
    let (mut e, _live) = engine();
    let src = "var p = document.createElement('p'); var list = p.childNodes;\n\
        p.appendChild(document.createElement('c0')); p.appendChild(document.createElement('c1'));\n\
        list.extra = 1; list[0] = 'no'; list[5] = 'no';\n\
        var d = Object.getOwnPropertyDescriptor(list, '1');\n\
        var strict = (function () { 'use strict'; try { list[0] = 1; return 'no error'; } catch (err) { return err.constructor.name; } })();\n\
        [list[0].nodeName, list[1].nodeName, list[2], list.length, 0 in list, 2 in list, Object.keys(list).join('+'),\n\
         d.value === list[1], d.writable, d.enumerable, strict, Reflect.ownKeys(list).length, list.hasOwnProperty(5)].join()";
    assert_eq!(eval(&mut e, &format!("{JUNK}{src}")), "c0,c1,,2,true,false,0+1+extra,true,false,true,TypeError,3,false");
    // An object without hooks is an ordinary object: a new property is an ordinary property.
    assert_eq!(eval(&mut e, "p[0] = 'own'; p.x = 2; delete p.x; [p[0], Object.keys(p).join('+'), 'x' in p].join()"), "own,0,false");
}

/// A definition of a property that the host calculates goes to the setter of the host. Before the fix, the engine
/// tried to change a property that is not in the shape, and the host process stopped with a panic.
#[test]
fn a_definition_of_a_calculated_property_goes_to_the_host() {
    let (mut e, _live) = engine();
    let src = "var p = document.createElement('p'); var list = p.childNodes; p.appendChild(document.createElement('c0'));\n\
        var r = [Reflect.defineProperty(list, '0', { value: 1 }), Reflect.defineProperty(list, '0', { get() { return 1; } }),\n\
            Reflect.defineProperty(list, '0', { enumerable: true })];\n\
        try { Object.defineProperty(list, '0', { value: 1 }); r.push('no error'); } catch (err) { r.push(err.constructor.name); }\n\
        try { Object.freeze(list); r.push('no error'); } catch (err) { r.push(err.constructor.name); }\n\
        r.push(list[0].nodeName, Object.getOwnPropertyDescriptor(list, '0').get === undefined); r.join()";
    assert_eq!(eval(&mut e, src), "false,false,false,TypeError,TypeError,c0,true");
}

#[test]
fn a_method_checks_the_type_of_this() {
    let (mut e, _live) = engine();
    let src = "var n = document.createElement('n'); var out = [];\n\
        [{}, n.childNodes, 1, undefined].forEach(function (v) { try { Node.appendChild.call(v, n); out.push('ok'); } catch (err) { out.push(err.constructor.name + ':' + err.message); } });\n\
        try { n.appendChild({}); } catch (err) { out.push(err.message); }\n\
        out.join()";
    let illegal = "TypeError:Illegal invocation";
    assert_eq!(eval(&mut e, src), format!("{illegal},{illegal},{illegal},{illegal},The argument is not a node"));
}

#[test]
fn a_handle_keeps_a_node_that_no_script_refers_to() {
    let (mut e, live) = engine();
    eval(&mut e, JUNK);
    let create = e.vm().eval_source("document.createElement", false).unwrap();
    let create = e.root(create);
    let name = e.vm().str("held");
    let node = e.call(e.value(create), Value::UNDEFINED, &[name]).unwrap();
    let node = e.root(node);
    eval(&mut e, "junk(); junk()");
    e.gc();
    assert_eq!(live.get(), 1);
    // The host calls a method of the node with the value of the handle.
    let listener = e.vm().eval_source("(function (ev) { junk(); return ev + this.nodeName; })", false).unwrap();
    // The next script can collect. Thus the listener needs a handle.
    let listener = e.root(listener);
    let add = e.vm().eval_source("Node.addEventListener", false).unwrap();
    let kind = e.vm().str("tick");
    e.call(add, e.value(node), &[kind, e.value(listener)]).unwrap();
    e.unroot(listener);
    eval(&mut e, "junk()");
    e.gc();
    let dispatch = e.vm().eval_source("Node.dispatchEvent", false).unwrap();
    let kind = e.vm().str("tick");
    let r = e.call(dispatch, e.value(node), &[kind]).unwrap();
    assert_eq!(e.vm().to_rust_string(r).unwrap(), "tickheld");

    e.unroot(node);
    e.gc();
    assert_eq!(live.get(), 0);
    assert!(e.value(node).is_undefined());
}

#[test]
fn a_listener_can_change_the_tree_during_the_dispatch() {
    let (mut e, live) = engine();
    // The first listener removes all listeners and the node from the tree. The dispatch holds the second listener
    // and the node in Rust local variables.
    let src = "var root = document.createElement('root'); var log = [];\n\
        (function () {\n\
            var n = document.createElement('n'); root.appendChild(n);\n\
            n.addEventListener('go', function () { this.removeListeners(); root.removeChild(this); junk(); log.push('first'); });\n\
            n.addEventListener('go', function () { junk(); log.push('second:' + this.nodeName + this.parentNode); return { done: this }; });\n\
        })();\n\
        var r = root.childNodes[0].dispatchEvent('go'); log.push(r.done.nodeName); r = null; log.join()";
    assert_eq!(eval(&mut e, &format!("{JUNK}{src}")), "first,second:nnull,n");
    e.gc();
    assert_eq!(live.get(), 1);
}

#[test]
fn a_weak_ref_and_a_registry_see_the_collection_of_a_node() {
    let (mut e, live) = engine();
    let src = "var log = []; var fr = new FinalizationRegistry(function (held) { log.push(held); });\n\
        var w = (function () { var n = document.createElement('n'); n.self = n; fr.register(n, 'node n'); return new WeakRef(n); })(); 0";
    eval(&mut e, src);
    e.gc();
    e.run_jobs().unwrap();
    assert_eq!(live.get(), 0);
    assert_eq!(eval(&mut e, "[String(w.deref()), log.join()].join()"), "undefined,node n");
}

/// A host finds an object again while something else keeps it, and not after a collection that freed it.
#[test]
fn a_weak_reference_of_the_host() {
    let mut engine = Engine::new();
    let weak = {
        let vm = engine.vm();
        let (kept, lost) = (vm.new_object(), vm.new_object());
        let refs = [Value::obj(kept), Value::obj(lost)].map(|v| vm.new_weak(v));
        assert!(refs.iter().all(|r| vm.weak_target(*r).is_some()));
        vm.root(Value::obj(kept));
        refs.map(|r| vm.root(r))
    };
    engine.gc();
    let vm = engine.vm();
    let [kept, lost] = weak.map(|h| vm.handle_value(h));
    assert!(vm.weak_target(kept).is_some());
    assert!(vm.weak_target(lost).is_none());
}

#[test]
fn the_roots_hook_keeps_a_node_of_the_host_state() {
    let (mut e, live) = engine();
    eval(&mut e, JUNK);
    // The script has no reference to the node after the call, and it collects before its end.
    eval(&mut e, "document.hold(document.createElement('held')); junk(); junk()");
    e.gc();
    assert_eq!(live.get(), 1);
    let node = e.vm().host_state::<Dom>().unwrap().held[0];
    let name = e.vm().eval_source("(function () { return this.nodeName; })", false).unwrap();
    let r = e.call(name, node, &[]).unwrap();
    assert_eq!(e.vm().to_rust_string(r).unwrap(), "held");

    e.vm().host_state_mut::<Dom>().unwrap().held.clear();
    e.gc();
    assert_eq!(live.get(), 0);
}
