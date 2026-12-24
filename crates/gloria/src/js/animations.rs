//! The native functions of the Web Animations API (`animations.js`): `Animation`, `KeyframeEffect`, the timelines,
//! `Element.animate`, and `getAnimations`.
//!
//! The state of an animation is in `crate::animate::Animator` of the document of the caller. The `Animation`
//! object of a script holds a handle (`AnimHandle`) that only `animations.js` has: the animator keeps an
//! animation that has no effect now only while the handle lives. Rust takes the document from the caller
//! (`page::Core`), and it checks that a handle belongs to that document. The keyframes that a script gave for an
//! animation count in the Blob budget of the page, and a document has a largest number of animations and an
//! effect has a largest number of keyframes (`animate::MAX_SCRIPT_ANIMATIONS`, `MAX_KEYFRAMES`).

use super::{arg, core, string, with_core, R};
use crate::animate::{AnimId, Animator, Composite, EffectInit, Fill, Part, Notes, AnimOp as Op, PlayState, PlaybackKind, Replace, ScriptFrame, Timing, KEYFRAME_BYTES, MAX_KEYFRAMES};
use crate::budget::Charge;
use crate::css::properties::{canonical_name, easing_from_text, shorthand, Prop};
use crate::dom::{DomTree, NodeId};
use crate::style::AnimationDirection;
use gloria_js::heap::{HostObject, Tracer};
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::collections::HashMap;
use std::rc::Rc;

/// The handle of the animation of an `Animation` object.
struct AnimHandle {
    doc: u64,
    id: AnimId,
    /// The animator keeps the animation while this token lives (`Animator::create`).
    _token: Rc<()>,
}

impl HostObject for AnimHandle {
    fn trace(&self, _: &mut Tracer) {}
}

/// The animator of the document of the caller, at the time of the Clock if no effect runs.
fn animator(vm: &mut Vm) -> JsResult<Option<&mut Animator>> {
    let read = match core(vm) {
        Some(c) => {
            let (now, zero) = (c.script_clock(), c.time_origin());
            c.animator.sync(now, zero)
        }
        None => 0,
    };
    vm.tick(read as u64 / 16)?;
    Ok(core(vm).map(|c| &mut c.animator))
}

/// The number of the animation of a handle of the document of the caller.
fn handle(vm: &mut Vm, v: Value) -> JsResult<AnimId> {
    let found = vm.host_data::<AnimHandle>(v).map(|h| (h.doc, h.id));
    match (found, core(vm).map(|c| c.doc_id)) {
        (Some((doc, id)), Some(now)) if doc == now => Ok(id),
        _ => vm.type_err("The animation is not an animation of this document"),
    }
}

fn new_handle(vm: &mut Vm, id: AnimId, token: Rc<()>) -> Value {
    let doc = core(vm).map_or(0, |c| c.doc_id);
    let proto = vm.realm.object_proto;
    Value::obj(vm.new_host_object(proto, Box::new(AnimHandle { doc, id, _token: token })))
}

fn opt_num(v: Option<f64>) -> Value {
    v.map_or(Value::NULL, Value::num)
}

fn num_arg(v: Value) -> Option<f64> {
    v.as_num().filter(|n| !n.is_nan())
}

/// Makes the style and the layout current: the animations of CSS then follow the styles of the document.
fn current(vm: &mut Vm) {
    with_core(vm, |vm, core| core.update_layout(vm));
}

fn restyle(vm: &mut Vm, nodes: impl IntoIterator<Item = Option<NodeId>>) {
    for n in nodes.into_iter().flatten() {
        crate::dom::request_restyle(vm, n);
    }
}

/// `$.animNew(origin)`: a new idle animation without an effect. `origin` is the origin time of its timeline, or
/// `null` for no timeline. The result is `[handle, number]`. A RangeError: the document has too many animations.
fn anim_new(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let origin = num_arg(arg(args, 0));
    let token = Rc::new(());
    // A document that left its frame has no animator: the limit of the animations is not the reason.
    let Some(animator) = animator(vm)? else { return super::dom_err(vm, "InvalidStateError", "The document of the animation left its frame") };
    let Some(id) = animator.create(origin, &token) else {
        // The animations that the script dropped go away at the next collection.
        vm.request_gc();
        return vm.range_err("The document has too many Animation objects");
    };
    let h = new_handle(vm, id, token);
    Ok(Value::obj(vm.new_array(vec![h, Value::num(id as f64)])))
}

/// `$.animAdopt(number)`: the handle of an animation that the cascade made, for its new `Animation` object.
/// `null`: the document has no such animation.
fn anim_adopt(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let Some(id) = arg(args, 0).as_num() else { return Ok(Value::NULL) };
    let token = Rc::new(());
    if !animator(vm)?.is_some_and(|a| a.adopt(id as AnimId, &token)) {
        return Ok(Value::NULL);
    }
    Ok(new_handle(vm, id as AnimId, token))
}

const FILLS: [Fill; 5] = [Fill::None, Fill::Forwards, Fill::Backwards, Fill::Both, Fill::Auto];
const DIRECTIONS: [AnimationDirection; 4] = [AnimationDirection::Normal, AnimationDirection::Reverse, AnimationDirection::Alternate, AnimationDirection::AlternateReverse];
const COMPOSITES: [Composite; 3] = [Composite::Replace, Composite::Add, Composite::Accumulate];

fn index(v: Value, len: usize) -> usize {
    (v.as_num().unwrap_or(0.0).max(0.0) as usize).min(len - 1)
}

/// The timing of an effect from the list of the bindings: `[delay, endDelay, fill, iterationStart, iterations,
/// duration, direction, easing]`. The bindings checked the values; a value that is not valid becomes the default.
fn timing_arg(vm: &mut Vm, v: Value) -> JsResult<Timing> {
    let list = super::net::list(vm, v)?;
    let at = |i: usize| list.get(i).copied().unwrap_or(Value::UNDEFINED);
    let number = |i: usize, default: f64| at(i).as_num().filter(|n| !n.is_nan()).unwrap_or(default);
    let easing = match at(7) {
        v if v.is_string() => easing_from_text(&string(vm, v)?),
        _ => None,
    };
    Ok(Timing {
        delay: number(0, 0.0),
        end_delay: number(1, 0.0),
        fill: FILLS[index(at(2), 5)],
        iteration_start: number(3, 0.0).max(0.0),
        iterations: number(4, 1.0).max(0.0),
        duration: at(5).as_num().filter(|n| *n >= 0.0),
        direction: DIRECTIONS[index(at(6), 4)],
        easing: easing.unwrap_or(crate::style::Easing::Linear),
    })
}

fn timing_value(vm: &mut Vm, t: &Timing) -> Value {
    let easing = vm.str(&t.easing.text());
    let list = vec![
        Value::num(t.delay),
        Value::num(t.end_delay),
        Value::num(FILLS.iter().position(|f| *f == t.fill).unwrap_or(4) as f64),
        Value::num(t.iteration_start),
        Value::num(t.iterations),
        opt_num(t.duration),
        Value::num(DIRECTIONS.iter().position(|d| *d == t.direction).unwrap_or(0) as f64),
        easing,
    ];
    Value::obj(vm.new_array(list))
}

/// The keyframes of a script from the list of the bindings: each one is `[offset, easing, composite, [name,
/// value, ...]]`. Returns the keyframes and the bytes that they hold. A declaration that is not valid has no
/// effect. A RangeError: the list has too many keyframes.
fn frames_arg(vm: &mut Vm, v: Value) -> JsResult<(Vec<ScriptFrame>, usize)> {
    let list = super::net::list(vm, v)?;
    if list.len() > MAX_KEYFRAMES {
        return vm.range_err("The effect has too many keyframes");
    }
    let mut frames = Vec::with_capacity(list.len());
    let mut bytes = 0;
    for f in list {
        let parts = super::net::list(vm, f)?;
        let at = |i: usize| parts.get(i).copied().unwrap_or(Value::UNDEFINED);
        let offset = at(0).as_num().filter(|n| (0.0..=1.0).contains(n)).unwrap_or(0.0);
        let easing = easing_from_text(&string(vm, at(1))?).unwrap_or(crate::style::Easing::Linear);
        let composite = at(2).as_num().filter(|n| *n >= 0.0).map(|n| COMPOSITES[(n as usize).min(2)]);
        let values = super::net::list(vm, at(3))?;
        let mut decls = Vec::new();
        for pair in values.chunks(2) {
            let name = string(vm, pair[0])?;
            let value = string(vm, pair.get(1).copied().unwrap_or(Value::UNDEFINED))?;
            // The parser reads each byte of the value.
            vm.tick((name.len() + value.len()) as u64 / super::BYTES_PER_STEP + 1)?;
            bytes += name.len() + value.len();
            if let Some(list) = crate::css::sheet::parse_declaration(&name, &value, false) {
                decls.extend(list.into_iter().filter(|d| !d.important && !matches!(d.decl, crate::css::properties::Decl::All(_))));
            }
        }
        bytes += KEYFRAME_BYTES + decls.len() * std::mem::size_of::<crate::css::properties::Declaration>();
        frames.push(ScriptFrame { offset, easing, composite, decls });
    }
    Ok((frames, bytes))
}

/// `$.animSetEffect(handle, target, part, composite, timing, frames, accumulate)`: gives an animation a keyframe
/// effect. `accumulate`: true for `iterationComposite: 'accumulate'`.
/// `part`: 0 the element, 1 its marker, 2 its `::before`, 3 its `::after`, 4 another pseudo-element.
/// `frames` is the list of the keyframes of a script, or `null`: the effect keeps the keyframes that it has
/// (the keyframes of CSS, for example). A RangeError: the effect has too many keyframes, or the page has no
/// memory for them.
fn anim_set_effect(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    let target = match arg(args, 1) {
        v if v.is_nullish() => None,
        v => Some(super::node_arg(vm, v)?).filter(|n| vm.is_element(*n)),
    };
    let part = Part::from_number(index(arg(args, 2), 6));
    let composite = COMPOSITES[index(arg(args, 3), 3)];
    let timing = timing_arg(vm, arg(args, 4))?;
    let (frames, charge) = match arg(args, 5) {
        v if v.is_nullish() => (None, None),
        v => {
            let (frames, bytes) = frames_arg(vm, v)?;
            let foreign = super::worker::foreign(vm);
            let Some(c) = core(vm) else { return Ok(Value::UNDEFINED) };
            let Some(charge) = Charge::take(&c.blob_held, bytes, foreign) else {
                vm.request_gc();
                return vm.range_err("The page has no memory for the keyframes");
            };
            (Some(frames), Some(charge))
        }
    };
    let accumulate = vm.to_boolean(arg(args, 6));
    let init = EffectInit { target, part, timing, composite, accumulate, frames, charge };
    let nodes = animator(vm)?.map(|a| a.set_effect(id, Some(init)));
    restyle(vm, nodes.into_iter().flatten());
    Ok(Value::UNDEFINED)
}

/// `$.animClearEffect(handle)`: the animation has no effect.
fn anim_clear_effect(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    let nodes = animator(vm)?.map(|a| a.set_effect(id, None));
    restyle(vm, nodes.into_iter().flatten());
    Ok(Value::UNDEFINED)
}

/// `$.animTiming(handle)`: the timing of the effect of an animation, or `null` if it has no effect.
fn anim_timing(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    current(vm);
    match animator(vm)?.and_then(|a| a.timing(id)) {
        Some(t) => Ok(timing_value(vm, &t)),
        None => Ok(Value::NULL),
    }
}

/// `$.animTarget(handle)`: the target of the effect of an animation, or `null`.
fn anim_target(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    Ok(super::nv(animator(vm)?.and_then(|a| a.target(id))))
}

/// `$.animSetTiming(handle, timing, set)`: sets the timing of the effect. `set` has a bit for each member that
/// the script gave (`animate::SET_DURATION` and the others).
fn anim_set_timing(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    let timing = timing_arg(vm, arg(args, 1))?;
    let set = arg(args, 2).as_num().unwrap_or(0.0) as u8;
    let node = animator(vm)?.and_then(|a| {
        a.set_timing(id, timing, set);
        a.target(id)
    });
    restyle(vm, [node]);
    Ok(Value::UNDEFINED)
}

/// `$.animState(handle)`: `[playState, pending, currentTime, startTime, playbackRate, replaceState, relevant,
/// kind, name, part, composite]`. `playState`: 0 idle, 1 running, 2 paused, 3 finished. `replaceState`: 0 active, 1 removed,
/// 2 persisted. `kind`: 0 of a script, 1 of `animation-name`, 2 a transition. `null`: the animation is gone.
fn anim_state(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    let Some(i) = animator(vm)?.and_then(|a| a.info(id)) else { return Ok(Value::NULL) };
    let name = vm.str(&i.name);
    let list = vec![
        Value::num(match i.state {
            PlayState::Idle => 0.0,
            PlayState::Running => 1.0,
            PlayState::Paused => 2.0,
            PlayState::Finished => 3.0,
        }),
        Value::bool(i.pending),
        opt_num(i.current),
        opt_num(i.start),
        Value::num(i.rate),
        Value::num(match i.replace {
            Replace::Active => 0.0,
            Replace::Removed => 1.0,
            Replace::Persisted => 2.0,
        }),
        Value::bool(i.relevant),
        Value::num(i.kind as f64),
        name,
        Value::num(i.part.number() as f64),
        Value::num(match i.composite {
            Composite::Replace => 0.0,
            Composite::Add => 1.0,
            Composite::Accumulate => 2.0,
        }),
    ];
    Ok(Value::obj(vm.new_array(list)))
}

/// `$.animOp(handle, operation, value)`: an operation of the `Animation` interface. The result is the name of
/// the exception if the state does not allow the operation, `true` for a `cancel` of an animation that was not
/// idle, and `false` if not.
fn anim_op(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    let name = string(vm, arg(args, 1))?;
    let v = arg(args, 2);
    let number = v.as_num().filter(|n| n.is_finite()).unwrap_or(0.0);
    let op = match name.as_str() {
        "play" => Op::Play,
        "pause" => Op::Pause,
        "finish" => Op::Finish,
        "cancel" => Op::Cancel,
        "reverse" => Op::Reverse,
        "updateRate" => Op::UpdateRate(number),
        "currentTime" => Op::SetCurrent(num_arg(v)),
        "startTime" => Op::SetStart(num_arg(v)),
        "rate" => Op::SetRate(number),
        "persist" => Op::Persist,
        "timeline" => Op::SetTimeline(num_arg(v)),
        _ => return vm.type_err("not an operation of an animation"),
    };
    let Some(a) = animator(vm)? else { return Ok(Value::FALSE) };
    let done = a.op(id, op);
    let node = a.target(id);
    restyle(vm, [node]);
    match done {
        Ok(was) => Ok(Value::bool(was)),
        Err(name) => Ok(vm.str(name)),
    }
}

/// `$.animComputed(timing, handle)`: the calculated timing of an effect with the timing `timing`: `[endTime,
/// activeDuration, localTime, progress, currentIteration]`. `handle` is the animation of the effect, or `null`.
fn anim_computed(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let timing = timing_arg(vm, arg(args, 0))?;
    let (local, rate) = match arg(args, 1) {
        v if v.is_nullish() => (None, 1.0),
        v => {
            let id = handle(vm, v)?;
            animator(vm)?.and_then(|a| a.local(id)).unwrap_or((None, 1.0))
        }
    };
    let c = timing.compute(local, rate);
    let list = vec![Value::num(timing.end_time()), Value::num(timing.active_duration()), opt_num(local), opt_num(c.progress), opt_num(c.iteration)];
    Ok(Value::obj(vm.new_array(list)))
}

/// `$.animKeyframes(handle)`: the keyframes of an effect whose values come from CSS, with the computed values
/// of its target: each one is `[offset, easing, [name, value, ...]]`. `null`: the keyframes are the keyframes of a
/// script, which the bindings have.
fn anim_keyframes(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    current(vm);
    let Some(a) = animator(vm)? else { return Ok(Value::NULL) };
    let (Some(frames), Some(_)) = (a.css_frames(id), a.target(id)) else { return Ok(Value::NULL) };
    let mut out = Vec::with_capacity(frames.len());
    for (offset, easing, style, props, customs) in frames {
        vm.tick((props.len() + customs.len()) as u64 + 1)?;
        let mut values = Vec::with_capacity(props.len() * 2);
        for p in props {
            let text = super::collections::computed_text(vm, super::collections::Owner::None, &style, p.name()).unwrap_or_default();
            values.push(vm.str(p.name()));
            values.push(vm.str(&text));
        }
        for (name, text) in customs {
            values.push(vm.str(&name));
            values.push(vm.str(&text));
        }
        let values = Value::obj(vm.new_array(values));
        let easing = vm.str(&easing.text());
        out.push(Value::obj(vm.new_array(vec![Value::num(offset), easing, values])));
    }
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.animList(node, subtree)`: the numbers of the relevant animations of an element (with `subtree`: and of its
/// pseudo-elements and of its descendants), or of the document of the caller if `node` is `null`, in the composite order.
fn anim_list(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let root = match arg(args, 0) {
        v if v.is_nullish() => None,
        v => Some(super::node_arg(vm, v)?),
    };
    let subtree = vm.to_boolean(arg(args, 1));
    current(vm);
    // The place of each element in the tree: the animations of CSS of an earlier element come first.
    let order: HashMap<NodeId, usize> = {
        let doc = vm.document();
        let nodes = vm.composed_descendants(doc);
        vm.tick(nodes.len() as u64 / 8 + 1)?;
        nodes.into_iter().enumerate().map(|(i, n)| (n, i)).collect()
    };
    let dom: &Vm = vm;
    let document = dom.document();
    let filter = |target: NodeId, pseudo: bool| match root {
        None => dom.in_document(target) && dom.owner_document(target) == Some(document),
        Some(r) if !subtree => target == r && !pseudo,
        Some(r) => {
            let mut cur = Some(target);
            while let Some(n) = cur {
                if n == r {
                    return true;
                }
                cur = dom.composed_parent(n);
            }
            false
        }
    };
    let place = |n: NodeId| order.get(&n).copied().unwrap_or(usize::MAX);
    let ids = match dom::state(dom).page.as_deref() {
        Some(c) => c.animator.list(&filter, &place),
        None => Vec::new(),
    };
    vm.tick(ids.len() as u64 * 4)?;
    let out: Vec<Value> = ids.into_iter().map(|id| Value::num(id as f64)).collect();
    Ok(Value::obj(vm.new_array(out)))
}

/// `$.animCommit(handle)`: writes the values of the effects of the target, up to the animation, into the `style`
/// attribute of the target. The result is `null`, or the name of the exception.
fn anim_commit(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let id = handle(vm, arg(args, 0))?;
    current(vm);
    let Some(a) = animator(vm)? else { return Ok(Value::NULL) };
    if a.target(id).is_none() {
        return Ok(Value::NULL);
    }
    // A pseudo-element has no `style` attribute.
    if a.part(id).is_some_and(|part| part != Part::Element) {
        return Ok(vm.str("NoModificationAllowedError"));
    }
    let Some((node, style, props, customs)) = a.committed(id) else { return Ok(vm.str("InvalidStateError")) };
    for p in props {
        vm.tick(4)?;
        if let Some(text) = super::collections::computed_text(vm, super::collections::Owner::None, &style, p.name()) {
            super::collections::set_decl(vm, node, p.name(), &text, false)?;
        }
    }
    for (name, text) in customs {
        vm.tick(4)?;
        super::collections::set_decl(vm, node, &name, &text, false)?;
    }
    Ok(Value::NULL)
}

/// `$.animEasing(text)`: the serialization of a timing function, or `null` if the text is not one.
fn anim_easing(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let text = string(vm, arg(args, 0))?;
    vm.tick(text.len() as u64 / super::BYTES_PER_STEP + 1)?;
    match easing_from_text(&text) {
        Some(e) => Ok(vm.str(&e.text())),
        None => Ok(Value::NULL),
    }
}

/// `$.animProp(name)`: true if the name is the name of a property of CSS that the engine knows.
fn anim_prop(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let name = string(vm, arg(args, 0))?;
    let name = canonical_name(&name);
    Ok(Value::bool(name.starts_with("--") || Prop::from_name(name).is_some() || shorthand(name).is_some()))
}

/// `$.timelineNow(origin)`: the time of a document timeline with the origin time `origin`: the time of the
/// last frame, which comes from `Core::now`.
fn timeline_now(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let origin = arg(args, 0).as_num().filter(|n| n.is_finite()).unwrap_or(0.0);
    Ok(animator(vm)?.map_or(Value::NULL, |a| Value::num(a.time() - origin)))
}

/// Gives the changes of the animations to the bindings (`hooks.animationsUpdate`): the numbers of the
/// animations whose state changed, the events (`[number, type, currentTime, timelineTime, scripted]`), and the
/// numbers of the animations that are gone. `last`: no other call follows in this `pump`.
pub(crate) fn deliver(vm: &mut Vm, notes: Notes, last: bool) -> JsResult<()> {
    let numbers = |vm: &mut Vm, list: &[AnimId]| {
        let list: Vec<Value> = list.iter().map(|id| Value::num(*id as f64)).collect();
        Value::obj(vm.new_array(list))
    };
    let changed = numbers(vm, &notes.changed);
    let gone = numbers(vm, &notes.gone);
    let mut events = Vec::with_capacity(notes.events.len());
    for e in &notes.events {
        let kind = vm.str(match e.kind {
            PlaybackKind::Finish => "finish",
            PlaybackKind::Cancel => "cancel",
            PlaybackKind::Remove => "remove",
        });
        events.push(Value::obj(vm.new_array(vec![Value::num(e.id as f64), kind, opt_num(e.current), opt_num(e.timeline), Value::bool(e.scripted)])));
    }
    let events = Value::obj(vm.new_array(events));
    super::hook(vm, "animationsUpdate", &[changed, events, gone, Value::bool(last)]).map(|_| ())
}

use crate::dom;

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("animNew", 1, anim_new),
        ("animAdopt", 1, anim_adopt),
        ("animSetEffect", 6, anim_set_effect),
        ("animClearEffect", 1, anim_clear_effect),
        ("animTiming", 1, anim_timing),
        ("animTarget", 1, anim_target),
        ("animSetTiming", 3, anim_set_timing),
        ("animState", 1, anim_state),
        ("animOp", 3, anim_op),
        ("animComputed", 2, anim_computed),
        ("animKeyframes", 1, anim_keyframes),
        ("animList", 2, anim_list),
        ("animCommit", 1, anim_commit),
        ("animEasing", 1, anim_easing),
        ("animProp", 1, anim_prop),
        ("timelineNow", 1, timeline_now),
    ];
    for (name, length, f) in list {
        vm.method(internal, name, *length, *f);
    }
}
