//! The tasks of a worker run in slices: the classic script of the worker, the callbacks of its timers, the
//! events of its requests, and the `message` events of its global scope.
//!
//! A worker runs on the thread of the page. A long task of a worker (a proof-of-work loop, a hash) must not stop
//! the page. Thus `Page::pump` runs such a task for one slice of steps, and the next calls continue it. The
//! engine keeps the suspended run (`gloria_js::Vm::call_sliced`); the design is in docs/browser-design.md,
//! section 9, "Workers", and docs/js-engine-design.md, section 5b.
//!
//! A run of the engine can suspend only if no native function is between the host and the interpreter. Thus the
//! page does not dispatch the event in one native call: it calls each listener itself (`js::events::Steps`), and
//! then it runs the microtasks (`Vm::run_jobs_sliced`). In the same way it calls the function of a timer itself,
//! and it runs the compiled script of the worker itself. The parts between these calls are short native calls.

use crate::host::{NetworkEvent, RequestId};
use crate::js;
use crate::js::events::Steps;
use crate::page::Page;
use crate::worker::Message;
use gloria_js::bytecode::FunctionProto;
use gloria_js::{EngineError, Handle, JsResult, RunState, Value, Vm};
use std::collections::VecDeque;
use std::rc::Rc;

/// The steps of one slice, if the host sets no other number (`Page::set_worker_budget`). The measurement is in
/// docs/performance.md, "A long task of a worker".
pub(crate) const DEFAULT_SLICE: u64 = 1_000_000;

/// The steps of one whole task of a worker, if the host sets no other number.
pub(crate) const DEFAULT_TASK: u64 = 10_000_000_000;

/// The largest number of times that the page reports rejected promises in one task, as in `Page::task`.
const REJECTION_ROUNDS: u8 = 8;

/// The state of a worker for its tasks that run in slices.
#[derive(Default)]
pub(crate) struct Long {
    task: Option<Box<LongTask>>,
    /// The network events of the requests of the worker. The worker gets them in its turn of `pump`, after the
    /// task that is suspended.
    net: VecDeque<(RequestId, NetworkEvent)>,
    /// The classic script of the worker, until its task starts: the text and the URL.
    first: Option<(String, String)>,
}

impl Long {
    /// True while a task of the worker is not at its end: the worker runs no other task.
    pub(crate) fn is_active(&self) -> bool {
        self.task.is_some()
    }

    /// True if the worker has work for the next turn: a task that is suspended, its script, or network events.
    pub(crate) fn has_work(&self) -> bool {
        self.task.is_some() || self.first.is_some() || !self.net.is_empty()
    }

    /// The script of a classic worker. Its task starts in the next turn of the worker.
    pub(crate) fn set_script(&mut self, source: String, url: String) {
        self.first = Some((source, url));
    }
}

/// The kind of a task. It tells the work at the end of the task.
#[derive(Clone, Copy)]
enum Kind {
    Message,
    /// The nesting level of the timer: a timer that the callback makes has the next level.
    Timer(u32),
    Script,
    Net,
}

struct LongTask {
    kind: Kind,
    stage: Stage,
    /// The steps of the parts of the task that are complete.
    used: u64,
    /// The root of the values of the dispatch (`Steps::held`).
    held: Option<Handle>,
}

/// The first part of a task: a short native call that makes the values of the task.
type Start = Box<dyn FnOnce(&mut Vm) -> JsResult<Begin>>;

/// What the first part of a task gives.
enum Begin {
    /// The dispatch of an event in steps.
    Dispatch(Steps),
    /// A call of a function: the function, `this`, and the arguments.
    Call(Value, Value, Vec<Value>),
    /// The compiled script of the worker.
    Script(Rc<FunctionProto>),
    /// Only the microtasks are left.
    Jobs,
}

enum Stage {
    Start(Start),
    /// The page asks the dispatch for the next listener.
    Dispatch(Steps),
    /// A run is suspended in the engine: the call of a listener of the dispatch (`Some`), or the call of the
    /// function of a timer or the script (`None`).
    Call(Option<Steps>),
    /// The microtasks. `suspended`: the engine keeps a run of them. `round` counts the reports of rejections.
    Jobs { suspended: bool, round: u8 },
    /// The page reports the promises that are rejected and have no handler.
    Rejections { round: u8 },
    End,
}

/// The end of one slice of a run.
enum CallEnd {
    Suspended,
    Returned(Handle),
    Threw(Handle),
    /// An error that no script can catch.
    Fatal(EngineError),
}

fn call_end(vm: &mut Vm, r: JsResult<RunState>) -> CallEnd {
    match r {
        Ok(RunState::Suspended) => CallEnd::Suspended,
        // The value is a root until the next part of the task reads it.
        Ok(RunState::Done(v)) => CallEnd::Returned(vm.root(v)),
        Err(v) => match vm.fatal.take() {
            Some(e) => CallEnd::Fatal(e),
            None => CallEnd::Threw(vm.root(v)),
        },
    }
}

impl Page {
    /// Sets the steps that a task of a worker can use. `slice` is the number of steps that the tasks of one
    /// worker use in one call of `pump`: a task that needs more continues in the next call, and `Pump::next_timer`
    /// is the current time until the task is at its end. `task` is the number of steps of one whole task: a task
    /// that needs more stops, and the `Worker` object gets an `error` event. 0 means no limit for each number;
    /// with a `slice` of 0 a task does not suspend. The defaults are 1 000 000 and 10 000 000 000.
    ///
    /// These tasks run in slices, with their microtasks: the classic script of a worker, the callback of a
    /// timer, the event of a request (`fetch`, `XMLHttpRequest`), and the `message` event of the global scope.
    /// Each other task of a worker has the step budget of a task of the page (`set_step_budget`), and a slice
    /// is not longer than that budget. A part of a task that cannot suspend (a callback of a native function)
    /// also has that budget after the end of its slice.
    pub fn set_worker_budget(&mut self, slice: u64, task: u64) {
        self.worker_slice = slice;
        self.worker_task_budget = task;
    }

    /// True while a task of a worker is suspended: the next call of `pump` continues it, and `Pump::next_timer`
    /// is the current time. A host that calls `pump` until the page has no work (a test, a program that makes
    /// a picture) reads this.
    pub fn has_suspended_task(&self) -> bool {
        self.workers.iter().any(|w| w.long.is_active())
    }

    /// The steps of the tasks of one worker in one `pump`. `u64::MAX`: no limit.
    pub(crate) fn worker_slice_steps(&self) -> u64 {
        match (self.worker_slice, self.step_budget) {
            (0, _) => u64::MAX,
            (slice, 0) => slice,
            (slice, budget) => slice.min(budget),
        }
    }

    /// The workers that are in a task that runs in slices.
    pub(crate) fn long_workers(&self) -> Vec<u32> {
        self.workers.iter().filter(|w| w.long.is_active()).map(|w| w.id).collect()
    }

    /// A network event of a request of a worker. The worker gets it in its next turn (`worker_net_tasks`).
    pub(crate) fn worker_net_event(&mut self, worker: u32, id: RequestId, event: NetworkEvent) {
        if let Some(long) = self.long_of(worker) {
            long.net.push_back((id, event));
        }
    }

    fn long_of(&mut self, id: u32) -> Option<&mut Long> {
        self.workers.iter_mut().find(|w| w.id == id).map(|w| &mut w.long)
    }

    /// Continues the task of the worker `id` that is suspended, for at most `left` steps. The worker is the
    /// current context. Returns true if the worker has no such task after the call.
    pub(crate) fn continue_long_task(&mut self, id: u32, left: &mut u64) -> bool {
        let Some(task) = self.long_of(id).and_then(|long| long.task.take()) else { return true };
        self.long_go(id, task, left)
    }

    /// Runs the task of one message of the owner of the worker `id`, for at most `left` steps. The worker is the
    /// current context. Returns false if the task is not at its end: `continue_long_task` goes on with it.
    pub(crate) fn message_task(&mut self, id: u32, message: Message, left: &mut u64) -> bool {
        self.long_start(id, Kind::Message, left, move |vm| {
            let args = crate::worker::message_values(vm, message)?;
            let event = js::hook(vm, "workerMessageEvent", &args)?;
            let scope = Value::obj(vm.realm.global);
            Ok(Begin::Dispatch(js::events::steps_begin(vm, scope, event)?))
        })
    }

    /// Runs the task of the classic script of the worker `id`, if the script did not run. Returns false if the
    /// task is not at its end.
    pub(crate) fn script_task(&mut self, id: u32, left: &mut u64) -> bool {
        let Some(long) = self.long_of(id).filter(|long| long.first.is_some()) else { return true };
        // The script waits for a slice with steps.
        if *left == 0 {
            return false;
        }
        let Some((source, url)) = long.first.take() else { return true };
        self.long_start(id, Kind::Script, left, move |vm| {
            match vm.compile_script_at(&source, &url, 0, 0) {
                Ok(proto) => Ok(Begin::Script(proto)),
                // A SyntaxError: the page reports it, and the microtasks run.
                Err(e) => {
                    js::events::report(vm, e)?;
                    Ok(Begin::Jobs)
                }
            }
        })
    }

    /// Runs the network events of the worker `id` that wait, in their order, while the slice has steps. The
    /// event of a request of a script is a task. Returns false if a task is not at its end.
    pub(crate) fn worker_net_tasks(&mut self, id: u32, left: &mut u64) -> bool {
        while *left > 0 {
            let Some((request, event)) = self.long_of(id).and_then(|long| long.net.pop_front()) else { break };
            if !self.c.fetches.contains_key(&request) {
                // The file of a module, for example. The page does the work, as for a document.
                self.net_event(request, event);
                continue;
            }
            let Some(out) = self.c.fetch_event(request, event) else { continue };
            let done = self.long_start(id, Kind::Net, left, move |vm| {
                let mut args = vec![Value::num(request.0 as f64)];
                args.extend(js::net::out_values(vm, out)?);
                js::hook(vm, "netEvent", &args)?;
                Ok(Begin::Jobs)
            });
            if !done {
                return false;
            }
        }
        true
    }

    /// Tells the bindings of the worker `id` that the state of a face of its font set changed, as `font_events`
    /// does for a document. Returns false if the task is not at its end.
    pub(crate) fn worker_fonts(&mut self, id: u32, left: &mut u64) -> bool {
        if *left == 0 || !self.c.fonts_watched || !std::mem::take(&mut self.c.fonts_changed) {
            return true;
        }
        self.long_start(id, Kind::Net, left, move |vm| {
            js::hook(vm, "fontsUpdate", &[])?;
            Ok(Begin::Jobs)
        })
    }

    /// Gives the resource entries of the performance timeline to the bindings of the worker `id`, as
    /// `stage_before_update` does for a document. Returns false if the task is not at its end.
    pub(crate) fn worker_timings(&mut self, id: u32, left: &mut u64) -> bool {
        if *left == 0 || !self.c.timings.due() {
            return true;
        }
        self.long_start(id, Kind::Net, left, move |vm| {
            js::hook(vm, "resourceEntries", &[])?;
            Ok(Begin::Jobs)
        })
    }

    /// Runs the timers of the worker `id` that are due, in the order of their times, while the slice has steps.
    /// The timers that are left run in the next `pump`. Returns false if a task is not at its end.
    pub(crate) fn worker_timers(&mut self, id: u32, left: &mut u64) -> bool {
        let now = self.c.clock_now();
        for timer in self.due_timers(now) {
            if *left == 0 {
                break;
            }
            let Some(nesting) = self.take_timer(timer, now) else { continue };
            let done = self.long_start(id, Kind::Timer(nesting), left, move |vm| {
                let call = js::hook(vm, "timerCall", &[Value::num(timer as f64)])?;
                if call.is_undefined() {
                    return Ok(Begin::Jobs);
                }
                let mut args = js::net::list(vm, call)?;
                let f = if args.is_empty() { Value::UNDEFINED } else { args.remove(0) };
                Ok(Begin::Call(f, Value::obj(vm.realm.global), args))
            });
            if !done {
                return false;
            }
        }
        true
    }

    /// Starts a task and runs it for at most `left` steps. `start` is its first part. Returns false if the task
    /// is not at its end. The caller gives a slice with steps: the first part runs in the call.
    fn long_start(&mut self, id: u32, kind: Kind, left: &mut u64, start: impl FnOnce(&mut Vm) -> JsResult<Begin> + 'static) -> bool {
        self.c.task_number += 1;
        let task = Box::new(LongTask { kind, stage: Stage::Start(Box::new(start)), used: 0, held: None });
        self.long_go(id, task, left)
    }

    /// Runs a task for at most `left` steps. The engine keeps the task if it is not at its end.
    fn long_go(&mut self, id: u32, mut task: Box<LongTask>, left: &mut u64) -> bool {
        if !self.long_slice(&mut task, left) {
            if let Some(long) = self.long_of(id) {
                long.task = Some(task);
            }
            return false;
        }
        self.long_ended(id, task.kind);
        true
    }

    /// The work after the end of a task.
    fn long_ended(&mut self, id: u32, kind: Kind) {
        // The task of this worker is at its end: the placeholders get the frames of its canvases.
        if !self.c.surface_offers.is_empty() {
            let suspended: Vec<u32> = self.long_workers().into_iter().filter(|w| *w != id).collect();
            self.c.commit_surfaces(&suspended);
        }
        if let Kind::Script = kind {
            // The messages wait until the script ran.
            if let Some(r) = self.c.workers.rec(id) {
                r.evaluated = true;
            }
            self.c.workers.last_start_heap = self.dom.engine().heap_size();
        }
    }

    /// The step limit of the next part of a task: the steps that the task has left.
    fn long_limit(&self, task: &LongTask) -> u64 {
        match self.worker_task_budget {
            0 => 0,
            budget => budget.saturating_sub(task.used).max(1),
        }
    }

    /// Runs a short part of a task as a native function. `None`: an error that no script can catch ended the part.
    fn long_part<T: 'static>(&mut self, task: &mut LongTask, left: &mut u64, f: impl FnOnce(&mut Vm) -> JsResult<T> + 'static) -> Option<T> {
        let limit = self.long_limit(task);
        self.dom.engine().set_step_limit(limit);
        let out = self.task_part(f);
        let steps = self.dom.engine().vm_ref().steps;
        task.used += steps;
        crate::work::worker_step(steps);
        if *left != u64::MAX {
            *left = left.saturating_sub(steps);
        }
        out
    }

    /// Runs the engine from the host, with no native function around the run: the run can suspend. `fresh`:
    /// the call starts a run; if not, it continues the suspended run.
    fn long_run<T>(&mut self, task: &mut LongTask, left: &mut u64, fresh: bool, f: impl FnOnce(&mut Vm) -> T) -> T {
        let limit = self.long_limit(task);
        let part_budget = self.step_budget;
        self.busy += 1;
        self.lend();
        let vm = self.dom.engine().vm();
        if fresh {
            vm.steps = 0;
        }
        // The limit is for the steps of this run: the count goes on when the run continues. A run cannot suspend
        // while a native function is in it (a callback of `map`, for example). Such a part gets the budget of a
        // task of the page after the end of the slice, so that a hostile worker cannot hold the page for the
        // budget of a whole task of a worker.
        let slice = if *left == u64::MAX { 0 } else { *left };
        let limit = match (limit, part_budget) {
            (limit, 0) => limit,
            (0, part) => vm.steps + slice + part,
            (limit, part) => limit.min(vm.steps + slice + part),
        };
        vm.set_step_limit(limit);
        vm.set_slice_budget(if *left == u64::MAX { 0 } else { (*left).max(1) });
        vm.fatal = None;
        let before = vm.steps;
        let out = f(vm);
        let now = vm.steps;
        crate::work::worker_step(now - before);
        if *left != u64::MAX {
            *left = left.saturating_sub(now - before);
        }
        if !vm.is_suspended() {
            task.used += now;
            vm.steps = 0;
        }
        self.take_back();
        self.busy -= 1;
        out
    }

    /// Runs the task for at most `left` steps. Returns true if the task is at its end.
    fn long_slice(&mut self, task: &mut LongTask, left: &mut u64) -> bool {
        // A timer that the callback of a timer makes has the next nesting level, in each slice.
        if let Kind::Timer(nesting) = task.kind {
            self.c.timer_nesting = nesting;
        }
        let done = self.long_stages(task, left);
        self.c.timer_nesting = 0;
        if done {
            let budget = self.step_budget;
            let engine = self.dom.engine();
            engine.set_slice_budget(0);
            engine.set_step_limit(budget);
            if let Some(held) = task.held.take() {
                engine.unroot(held);
            }
        }
        // A slice is not the end of the task: the frames of the canvases wait (`Core::commit_surfaces`).
        let waiting = if done { Vec::new() } else { std::mem::take(&mut self.c.surface_offers) };
        // The errors and the requests of the slice go out now.
        self.after_task();
        self.c.surface_offers.extend(waiting);
        done
    }

    fn long_stages(&mut self, task: &mut LongTask, left: &mut u64) -> bool {
        loop {
            if matches!(task.stage, Stage::End) {
                return true;
            }
            if *left == 0 {
                return false;
            }
            match std::mem::replace(&mut task.stage, Stage::End) {
                Stage::Start(start) => match self.long_part(task, left, start) {
                    Some(Begin::Dispatch(steps)) => {
                        task.held = Some(steps.held);
                        task.stage = Stage::Dispatch(steps);
                    }
                    Some(Begin::Call(f, this, args)) => {
                        // No collection runs between the part and this call: the values are in the frame then.
                        let end = self.long_run(task, left, true, |vm| {
                            let r = vm.call_sliced(f, this, &args);
                            call_end(vm, r)
                        });
                        if !self.long_call_end(task, left, None, end) {
                            return false;
                        }
                    }
                    Some(Begin::Script(proto)) => {
                        let end = self.long_run(task, left, true, |vm| {
                            let r = vm.run_program_sliced(proto);
                            call_end(vm, r)
                        });
                        if !self.long_call_end(task, left, None, end) {
                            return false;
                        }
                    }
                    Some(Begin::Jobs) => task.stage = Stage::Jobs { suspended: false, round: 0 },
                    None => {}
                },
                Stage::Dispatch(mut steps) => {
                    let next = self.long_part(task, left, move |vm| {
                        let call = js::events::steps_next(vm, &mut steps)?;
                        Ok((steps, call))
                    });
                    match next {
                        Some((steps, Some((f, this, args)))) => {
                            // No collection runs between the part and this call: the values are in the frame then.
                            let end = self.long_run(task, left, true, |vm| {
                                let r = vm.call_sliced(f, this, &args);
                                call_end(vm, r)
                            });
                            if !self.long_call_end(task, left, Some(steps), end) {
                                return false;
                            }
                        }
                        Some((_, None)) => task.stage = Stage::Jobs { suspended: false, round: 0 },
                        None => {}
                    }
                }
                Stage::Call(steps) => {
                    let end = self.long_run(task, left, false, |vm| {
                        let r = vm.resume();
                        call_end(vm, r)
                    });
                    if !self.long_call_end(task, left, steps, end) {
                        return false;
                    }
                }
                Stage::Jobs { suspended, round } => {
                    let state = self.long_run(task, left, !suspended, |vm| {
                        let r = if suspended { vm.resume() } else { vm.run_jobs_sliced() };
                        r.map_err(|v| vm.engine_error(v))
                    });
                    match state {
                        Ok(RunState::Done(_)) => task.stage = Stage::Rejections { round },
                        Ok(RunState::Suspended) => {
                            task.stage = Stage::Jobs { suspended: true, round };
                            return false;
                        }
                        Err(e) => self.task_error(Some(e)),
                    }
                }
                Stage::Rejections { round } => {
                    // A promise that is rejected and has no handler after the jobs: the page reports it.
                    let reported = self.long_part(task, left, |vm| {
                        js::idb::checkpoint(vm);
                        let unhandled = vm.take_unhandled_rejections();
                        for (promise, reason) in &unhandled {
                            js::hook(vm, "unhandledRejection", &[*promise, *reason])?;
                        }
                        Ok(!unhandled.is_empty())
                    });
                    if reported == Some(true) && round < REJECTION_ROUNDS {
                        task.stage = Stage::Jobs { suspended: false, round: round + 1 };
                    }
                }
                Stage::End => {}
            }
        }
    }

    /// The work after one slice of a run: the call of a listener of the dispatch (`steps`), or the call of the
    /// function of a timer or the script. Returns false if the run is suspended.
    fn long_call_end(&mut self, task: &mut LongTask, left: &mut u64, steps: Option<Steps>, end: CallEnd) -> bool {
        let (handle, threw) = match end {
            CallEnd::Suspended => {
                task.stage = Stage::Call(steps);
                return false;
            }
            CallEnd::Fatal(e) => {
                self.task_error(Some(e));
                return true;
            }
            CallEnd::Returned(h) => (h, false),
            CallEnd::Threw(h) => (h, true),
        };
        match steps {
            Some(mut steps) => {
                let steps = self.long_part(task, left, move |vm| {
                    let v = vm.handle_value(handle);
                    vm.unroot(handle);
                    js::events::steps_done(vm, &mut steps, if threw { Err(v) } else { Ok(v) })?;
                    Ok(steps)
                });
                if let Some(steps) = steps {
                    task.stage = Stage::Dispatch(steps);
                }
            }
            None => {
                // The error of the function of a timer, or of the script, goes to the report of the page.
                let reported = self.long_part(task, left, move |vm| {
                    let v = vm.handle_value(handle);
                    vm.unroot(handle);
                    if threw {
                        js::events::report(vm, v)?;
                    }
                    Ok(())
                });
                if reported.is_some() {
                    task.stage = Stage::Jobs { suspended: false, round: 0 };
                }
            }
        }
        true
    }
}
