//! The test host for agents: `$262.agent` and `setTimeout`. The API is in INTERPRETING.md of Test262.
//!
//! An agent is a second `Engine` on its own thread. It has its own heap. An engine and its agents share only
//! the blocks of SharedArrayBuffers (see `shared.rs`) and the `Hub`. All state is in the `TestHost` of an engine.
//! There is no state for the full process. Thus two tests that run at the same time do not see each other.
//!
//! When the engine that started the agents is dropped, it cancels its agents and waits until their threads end.
//!
//! Known debt:
//! - An agent that runs JavaScript in a loop does not see the cancellation. Its step limit stops it.
//!   An agent gets the step limit of the engine that started it.
//! - `$262.agent.broadcast` ignores its second argument. No test uses it.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::arg;
use super::arraybuffer::{buf, buffer_of, new_shared_buffer};
use super::atomics::deadline_after;
use super::shared::{lock, SharedBlock, Signal};
use crate::heap::*;
use crate::interp::{JsResult, Vm};
use crate::value::*;
use crate::{Engine, EngineError};

/// The stack of the thread of an agent.
const AGENT_STACK: usize = 64 << 20;

/// The longest time that the main thread sleeps without a timeout. After this time the engine reports that the step
/// limit was exceeded. This stops a test in which all agents wait for each other.
const MAX_SLEEP: Duration = Duration::from_secs(60);

/// The data that an engine and its agents share.
struct Hub {
    /// The messages of `$262.agent.report` that `$262.agent.getReport` did not read.
    reports: Mutex<VecDeque<String>>,
    /// The first error that stopped an agent.
    error: Mutex<Option<EngineError>>,
    /// The number of agents that did not end.
    live: AtomicUsize,
    /// The signal of the engine that started the agents.
    parent: Arc<Signal>,
}

const STARTING: u8 = 0;
const RUNNING: u8 = 1;
const ENDED: u8 = 2;

/// The data that an engine and one of its agents share.
#[derive(Default)]
struct Link {
    /// The signal of the engine of the agent.
    signal: Arc<Signal>,
    /// The broadcast that the agent did not take.
    inbox: Mutex<Option<Broadcast>>,
    state: AtomicU8,
}

impl Link {
    fn state(&self) -> u8 {
        self.state.load(Ordering::SeqCst)
    }
}

struct Broadcast {
    block: Arc<SharedBlock>,
    max_len: Option<usize>,
}

struct AgentHandle {
    link: Arc<Link>,
    thread: Option<JoinHandle<()>>,
}

/// The state of an engine that is an agent.
struct AgentSide {
    /// The function that `receiveBroadcast` got.
    callback: Value,
    /// The agent called `leaving`.
    leaving: bool,
}

struct Timer {
    due: Instant,
    id: u64,
    callback: Value,
}

/// The state of the test host of one engine.
pub struct TestHost {
    timers: Vec<Timer>,
    next_timer_id: u64,
    hub: Arc<Hub>,
    /// The agents that this engine started.
    agents: Vec<AgentHandle>,
    /// `Some` if this engine is an agent.
    side: Option<AgentSide>,
}

impl TestHost {
    fn new(hub: Arc<Hub>, side: Option<AgentSide>) -> Box<TestHost> {
        Box::new(TestHost { timers: Vec::new(), next_timer_id: 1, hub, agents: Vec::new(), side })
    }

    /// Add the values that the GC must keep.
    pub fn trace(&self, out: &mut Vec<Value>) {
        out.extend(self.timers.iter().map(|t| t.callback));
        out.extend(self.side.iter().map(|s| s.callback));
    }

    /// The time of the first timer.
    pub fn next_timer(&self) -> Option<Instant> {
        self.timers.iter().map(|t| t.due).min()
    }
}

impl Drop for TestHost {
    fn drop(&mut self) {
        for a in &self.agents {
            a.link.signal.cancelled.store(true, Ordering::SeqCst);
            a.link.signal.wake();
        }
        for a in &mut self.agents {
            if let Some(t) = a.thread.take() {
                let _ = t.join();
            }
        }
    }
}

fn host(vm: &mut Vm) -> &mut TestHost {
    vm.events.host.as_mut().expect("the test host is installed")
}

/// Stop the engine with an error that JavaScript cannot catch.
fn fatal<T>(vm: &mut Vm, error: EngineError) -> JsResult<T> {
    vm.fatal = Some(error);
    Err(Value::EMPTY)
}

/// Put the thread to sleep until `ready` is true or the time is `deadline`. Both results are `Ok`.
/// A thread that changes the result of `ready` must wake the signal of this engine.
///
/// A sleep without a deadline is an error when no agent can end it: the engine has no agents that run.
/// `what` is the name of the operation in that error.
pub fn sleep_until(vm: &mut Vm, deadline: Option<Instant>, what: &str, mut ready: impl FnMut() -> bool) -> JsResult<()> {
    let signal = vm.events.signal.clone();
    let hub = vm.events.host.as_ref().map(|h| h.hub.clone());
    let is_agent = vm.events.host.as_ref().is_some_and(|h| h.side.is_some());
    // An agent sleeps until the cancellation at the latest. The main thread has no cancellation.
    let guarded = deadline.is_none() && !is_agent;
    let limit = if guarded { Some(Instant::now() + MAX_SLEEP) } else { deadline };
    let (mut done, mut hopeless) = (false, false);
    signal.wait_until(limit, || {
        done = ready();
        hopeless = guarded && hub.as_ref().is_none_or(|h| h.live.load(Ordering::SeqCst) == 0);
        done || hopeless
    });
    if done || (deadline.is_some() && !signal.is_cancelled()) {
        return Ok(());
    }
    if hopeless {
        if let Some(e) = hub.and_then(|h| lock(&h.error).clone()) {
            return fatal(vm, e);
        }
        return vm.unsupported(&format!("{what} without a timeout when no other agent runs"));
    }
    fatal(vm, EngineError::StepLimit)
}

/// Sleep until an event is ready for `run_events`, for `max` at most. The result is false if no event can come:
/// then the function does not sleep.
pub fn wait_for_event(vm: &mut Vm, max: Duration) -> bool {
    let ev = &vm.events;
    let deadline = ev.next_deadline();
    // An agent can send a notification for an async wait. The engine itself cannot: its JavaScript code does not run now.
    let has_agents = ev.host.as_ref().is_some_and(|h| h.side.is_some() || h.hub.live.load(Ordering::SeqCst) > 0);
    if deadline.is_none() && (ev.async_waits.is_empty() || !has_agents) {
        return false;
    }
    let limit = Instant::now() + max;
    ev.signal.wait_until(Some(deadline.map_or(limit, |d| d.min(limit))), || ev.ready());
    true
}

/// The error of the engine for a completion that is not normal.
fn engine_error(vm: &mut Vm, thrown: Value) -> EngineError {
    vm.engine_error(thrown)
}

/// Call a function of the host: a timer callback or a broadcast callback. An error that the function throws stops the engine.
fn call_host_callback(vm: &mut Vm, f: Value, args: &[Value]) -> JsResult<()> {
    // The values are in Rust variables. Thus the GC must not run during the call.
    vm.native_depth += 1;
    let r = vm.call(f, Value::UNDEFINED, args);
    vm.native_depth -= 1;
    match r {
        Ok(_) => Ok(()),
        Err(e) => {
            let e = engine_error(vm, e);
            fatal(vm, e)
        }
    }
}

/// Run the first timer that is due. The result is false if no timer is due.
pub fn run_timer(vm: &mut Vm) -> JsResult<bool> {
    let Some(h) = vm.events.host.as_mut() else { return Ok(false) };
    let now = Instant::now();
    let Some(i) = (0..h.timers.len()).filter(|i| h.timers[*i].due <= now).min_by_key(|i| (h.timers[*i].due, h.timers[*i].id)) else {
        return Ok(false);
    };
    let t = h.timers.remove(i);
    call_host_callback(vm, t.callback, &[])?;
    Ok(true)
}

/// `setTimeout(callback, delay)`. `run_events` calls the callback. The harness file `atomicsHelper.js` uses this function
/// if it exists. If not, the harness polls the clock in promise jobs, and a long delay exceeds the step limit.
fn host_set_timeout(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let callback = arg(args, 0);
    if !vm.is_callable(callback) {
        return vm.type_err("The first argument of setTimeout must be a function");
    }
    let ms = vm.to_number(arg(args, 1))?;
    let ms = if ms.is_nan() { 0.0 } else { ms.max(0.0) };
    let Some(due) = deadline_after(ms) else { return vm.range_err("The delay of setTimeout is too long") };
    let h = host(vm);
    let id = h.next_timer_id;
    h.next_timer_id += 1;
    h.timers.push(Timer { due, id, callback });
    Ok(Value::num(id as f64))
}

fn agent_monotonic_now(_vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    static START: OnceLock<Instant> = OnceLock::new();
    Ok(Value::num(START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0))
}

fn agent_sleep(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let ms = vm.to_number(arg(args, 0))?;
    let ms = if ms.is_nan() { 0.0 } else { ms.max(0.0) };
    sleep_until(vm, deadline_after(ms), "$262.agent.sleep", || false)?;
    Ok(Value::UNDEFINED)
}

// ---- The functions of the engine that starts agents ----

fn agent_start(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let source = vm.to_rust_string(arg(args, 0))?;
    let step_limit = vm.step_limit;
    let hub = host(vm).hub.clone();
    let link = Arc::new(Link::default());
    hub.live.fetch_add(1, Ordering::SeqCst);
    let (hub2, link2) = (hub.clone(), link.clone());
    let spawned = std::thread::Builder::new().stack_size(AGENT_STACK).spawn(move || agent_thread(&source, &hub2, &link2, step_limit));
    let Ok(thread) = spawned else {
        hub.live.fetch_sub(1, Ordering::SeqCst);
        return vm.unsupported("$262.agent.start: the system did not start a thread");
    };
    host(vm).agents.push(AgentHandle { link: link.clone(), thread: Some(thread) });
    sleep_until(vm, None, "$262.agent.start", || link.state() != STARTING)?;
    Ok(Value::UNDEFINED)
}

fn agent_broadcast(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let Some(o) = buffer_of(&vm.heap, arg(args, 0)).filter(|o| buf(&vm.heap, *o).shared) else {
        return vm.type_err("$262.agent.broadcast requires a SharedArrayBuffer");
    };
    let b = buf(&vm.heap, o);
    let (block, max_len) = (b.block.clone().expect("a SharedArrayBuffer has a block"), b.max_len);
    let links: Vec<Arc<Link>> = host(vm).agents.iter().map(|a| a.link.clone()).collect();
    for l in &links {
        *lock(&l.inbox) = Some(Broadcast { block: block.clone(), max_len });
        l.signal.wake();
    }
    // An agent that ended does not take the message.
    let taken = || links.iter().all(|l| l.state() == ENDED || lock(&l.inbox).is_none());
    sleep_until(vm, None, "$262.agent.broadcast", taken)?;
    Ok(Value::UNDEFINED)
}

fn agent_get_report(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    let hub = host(vm).hub.clone();
    if let Some(text) = lock(&hub.reports).pop_front() {
        return Ok(vm.str(&text));
    }
    if let Some(e) = lock(&hub.error).clone() {
        return fatal(vm, e);
    }
    // The harness calls this function in a loop until a report comes. Without this check the loop does not end.
    // Read the queue again: an agent can add a report and then end between the two reads.
    if hub.live.load(Ordering::SeqCst) == 0 && lock(&hub.reports).is_empty() {
        let message = "$262.agent.getReport: there is no report, and no agent runs".to_string();
        return fatal(vm, EngineError::Thrown { name: None, message, pos: None, stack: None });
    }
    Ok(Value::NULL)
}

// ---- The functions of an agent ----

fn side(vm: &mut Vm) -> &mut AgentSide {
    host(vm).side.as_mut().expect("the engine is an agent")
}

fn agent_receive_broadcast(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let callback = arg(args, 0);
    if !vm.is_callable(callback) {
        return vm.type_err("$262.agent.receiveBroadcast requires a function");
    }
    side(vm).callback = callback;
    Ok(Value::UNDEFINED)
}

fn agent_report(vm: &mut Vm, _this: Value, args: &[Value]) -> JsResult<Value> {
    let text = vm.to_rust_string(arg(args, 0))?;
    let hub = host(vm).hub.clone();
    lock(&hub.reports).push_back(text);
    hub.parent.wake();
    Ok(Value::UNDEFINED)
}

fn agent_leaving(vm: &mut Vm, _this: Value, _args: &[Value]) -> JsResult<Value> {
    side(vm).leaving = true;
    Ok(Value::UNDEFINED)
}

/// The body of the thread of an agent.
fn agent_thread(source: &str, hub: &Arc<Hub>, link: &Arc<Link>, step_limit: u64) {
    crate::guard::set_stack_budget(AGENT_STACK - (1 << 20));
    let error = match catch_unwind(AssertUnwindSafe(|| run_agent(source, hub, link, step_limit))) {
        Ok(result) => result.err(),
        Err(_) => Some(EngineError::Thrown { name: None, message: "the engine of an agent panicked".into(), pos: None, stack: None }),
    };
    // A cancellation stops the agent with an error. That error is not a failure of the test.
    if !link.signal.is_cancelled() {
        if let Some(e) = error {
            lock(&hub.error).get_or_insert(e);
        }
    }
    link.state.store(ENDED, Ordering::SeqCst);
    hub.live.fetch_sub(1, Ordering::SeqCst);
    hub.parent.wake();
}

/// Run the script of an agent. Then handle broadcasts and events until the agent leaves or the host cancels it.
fn run_agent(source: &str, hub: &Arc<Hub>, link: &Arc<Link>, step_limit: u64) -> Result<(), EngineError> {
    let mut engine = Engine::new();
    engine.set_step_limit(step_limit);
    let vm = &mut engine.vm;
    vm.events.signal = link.signal.clone();
    let state = AgentSide { callback: Value::UNDEFINED, leaving: false };
    vm.events.host = Some(TestHost::new(hub.clone(), Some(state)));
    let agent = vm.new_object();
    for (name, len, f) in [
        ("receiveBroadcast", 1, agent_receive_broadcast as NativeFn),
        ("report", 1, agent_report),
        ("sleep", 1, agent_sleep),
        ("leaving", 0, agent_leaving),
        ("monotonicNow", 0, agent_monotonic_now),
    ] {
        vm.method(agent, name, len, f);
    }
    let h = vm.new_object();
    vm.data(h, "agent", Value::obj(agent), WC);
    let g = vm.realm.global;
    vm.data(g, "$262", Value::obj(h), WC);
    vm.method(g, "setTimeout", 2, host_set_timeout);

    link.state.store(RUNNING, Ordering::SeqCst);
    hub.parent.wake();
    engine.eval_script(source)?;
    loop {
        engine.run_jobs()?;
        let vm = &mut engine.vm;
        let (leaving, callback) = (side(vm).leaving, side(vm).callback);
        if leaving || link.signal.is_cancelled() {
            return Ok(());
        }
        let message = lock(&link.inbox).take();
        if let Some(m) = message {
            hub.parent.wake();
            if !callback.is_undefined() {
                let sab = new_shared_buffer(vm, m.block, m.max_len);
                if call_host_callback(vm, callback, &[Value::obj(sab)]).is_err() {
                    return Err(engine_error(vm, Value::UNDEFINED));
                }
            }
            continue;
        }
        let ev = &vm.events;
        if callback.is_undefined() && ev.async_waits.is_empty() && ev.next_deadline().is_none() {
            // The script did not call `receiveBroadcast`, and no event can come.
            return Ok(());
        }
        ev.signal.wait_until(ev.next_deadline(), || ev.ready() || lock(&link.inbox).is_some());
    }
}

/// The functions of `$262.agent` for the test host, and `setTimeout`.
pub fn install_test_agent(vm: &mut Vm, agent: ObjId) {
    let hub = Hub { reports: Mutex::default(), error: Mutex::default(), live: AtomicUsize::new(0), parent: vm.events.signal.clone() };
    vm.events.host = Some(TestHost::new(Arc::new(hub), None));
    for (name, len, f) in [
        ("start", 1, agent_start as NativeFn),
        ("broadcast", 1, agent_broadcast),
        ("getReport", 0, agent_get_report),
        ("sleep", 1, agent_sleep),
        ("monotonicNow", 0, agent_monotonic_now),
    ] {
        vm.method(agent, name, len, f);
    }
    let g = vm.realm.global;
    vm.method(g, "setTimeout", 2, host_set_timeout);
}

#[cfg(test)]
mod tests {
    use crate::{Engine, EngineError};
    use std::time::Duration;

    fn host() -> Engine {
        let mut e = Engine::new();
        e.install_test_host();
        e
    }

    const GET_REPORT: &str = "var r; while ((r = $262.agent.getReport()) === null) $262.agent.sleep(1); r";

    #[test]
    fn an_agent_gets_a_broadcast_and_a_notification() {
        let mut e = host();
        let source = r#"
            $262.agent.start(`$262.agent.receiveBroadcast(function (sab) {
                var a = new Int32Array(sab);
                Atomics.add(a, 1, 1);
                $262.agent.report(Atomics.wait(a, 0, 0));
                $262.agent.leaving();
            })`);
            var a = new Int32Array(new SharedArrayBuffer(8));
            $262.agent.broadcast(a.buffer);
            while (Atomics.load(a, 1) === 0) {}
            while (Atomics.notify(a, 0) === 0) $262.agent.sleep(1);
        "#;
        e.eval_script(source).unwrap();
        assert_eq!(e.eval_script(GET_REPORT).unwrap(), "ok");
    }

    #[test]
    fn a_notification_from_an_agent_settles_an_async_wait() {
        let mut e = host();
        let source = r#"
            $262.agent.start(`$262.agent.receiveBroadcast(function (sab) {
                var a = new Int32Array(sab);
                while (Atomics.notify(a, 0) === 0) $262.agent.sleep(1);
                $262.agent.leaving();
            })`);
            var a = new Int32Array(new SharedArrayBuffer(4));
            var out = [];
            Atomics.waitAsync(a, 0, 0).value.then(function (v) { out.push(v); });
            $262.agent.broadcast(a.buffer);
        "#;
        e.eval_script(source).unwrap();
        loop {
            e.run_jobs().unwrap();
            if !e.wait_for_event(Duration::from_secs(10)) {
                break;
            }
        }
        assert_eq!(e.eval_script("out.join()").unwrap(), "ok");
    }

    #[test]
    fn a_timer_and_the_timeout_of_an_async_wait_run_after_their_delay() {
        for start in [
            "setTimeout(function () { out = 'done'; }, 10);",
            "Atomics.waitAsync(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10).value.then(function (v) { out = v; });",
        ] {
            let mut e = host();
            e.eval_script(&format!("var out = 'wait'; {start}")).unwrap();
            e.run_jobs().unwrap();
            assert_eq!(e.eval_script("out").unwrap(), "wait");
            assert!(e.wait_for_event(Duration::from_secs(10)));
            e.run_jobs().unwrap();
            assert_ne!(e.eval_script("out").unwrap(), "wait");
            assert!(!e.wait_for_event(Duration::from_secs(10)));
        }
    }

    #[test]
    fn an_async_wait_that_cannot_end_does_not_block_the_host() {
        let mut e = host();
        e.eval_script("Atomics.waitAsync(new Int32Array(new SharedArrayBuffer(4)), 0, 0);").unwrap();
        e.run_jobs().unwrap();
        assert!(!e.wait_for_event(Duration::from_secs(10)));
    }

    #[test]
    fn the_error_of_an_agent_stops_get_report() {
        let mut e = host();
        e.eval_script("$262.agent.start(`throw new RangeError('x')`);").unwrap();
        let error = e.eval_script(GET_REPORT).unwrap_err();
        assert!(matches!(&error, EngineError::Thrown { name: Some(n), message, .. } if n == "RangeError" && message == "x"), "{error:?}");
    }

    #[test]
    fn a_wait_that_cannot_end_is_not_a_javascript_error() {
        let wait = "try { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0) } catch (e) { 'caught' }";
        assert!(matches!(Engine::new().eval_script(wait), Err(EngineError::Unsupported(_))));
        assert!(matches!(host().eval_script(wait), Err(EngineError::Unsupported(_))));
        let timed = "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5)";
        assert_eq!(Engine::new().eval_script(timed).unwrap(), "timed-out");
    }

    #[test]
    fn the_drop_of_the_engine_ends_an_agent_that_waits() {
        let mut e = host();
        let source = r#"
            $262.agent.start(`$262.agent.receiveBroadcast(function (sab) {
                var a = new Int32Array(sab);
                Atomics.add(a, 1, 1);
                Atomics.wait(a, 0, 0);
            })`);
            var a = new Int32Array(new SharedArrayBuffer(8));
            $262.agent.broadcast(a.buffer);
            while (Atomics.load(a, 1) === 0) {}
        "#;
        e.eval_script(source).unwrap();
        // The drop joins the thread of the agent. The test does not end if the agent does not end.
        drop(e);
    }
}
