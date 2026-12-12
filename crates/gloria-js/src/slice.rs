//! Runs that can suspend: a host runs a long script in slices. See docs/js-engine-design.md, section 5b.
//!
//! The interpreter keeps the state of a run in the VM: the frames, the registers, and the handlers. Thus a run
//! can return to the host at a safepoint and continue later, if no Rust code is between the host and the
//! interpreter loop. `call_sliced`, `run_program_sliced`, and `run_jobs_sliced` start such a run, and `resume`
//! continues it. A run of the interpreter that a native function started cannot suspend.

use crate::builtins::promise::{self, Cap, Job};
use crate::heap::ObjectKind;
use crate::interp::{JsResult, Over, Vm};
use crate::value::Value;
use crate::EngineError;

/// The result of a call that can suspend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RunState {
    /// The run ended with this value. For `run_jobs_sliced`, the value is `undefined`.
    Done(Value),
    /// The slice budget ended. The VM keeps the run. `Vm::resume` continues it.
    Suspended,
}

/// What the engine does when the run that can suspend ends.
enum After {
    /// The host gets the result.
    Host,
    /// The run is the handler of a promise reaction job: the result settles the derived promise.
    Reaction(Option<Cap>),
    /// The run is a step of an async function that a job continued.
    AsyncStep,
}

/// The run that can suspend.
struct Run {
    /// The index of the entry frame. `None`: the run is between two jobs.
    entry: Option<usize>,
    after: After,
    /// The run is a part of `run_jobs_sliced`: the job queue follows.
    jobs: bool,
}

/// The state of the runs that can suspend.
pub(crate) struct SliceState {
    /// The steps of one slice. 0: a run does not suspend.
    budget: u64,
    /// The value of `Vm::steps` at which the current slice ends. `u64::MAX`: no slice is active.
    end: u64,
    run: Option<Run>,
    /// True while the VM keeps a run for `resume`. The VM starts no other run then.
    pub(crate) suspended: bool,
}

impl Default for SliceState {
    fn default() -> SliceState {
        SliceState { budget: 0, end: u64::MAX, run: None, suspended: false }
    }
}

impl SliceState {
    pub(crate) fn trace(&self, roots: &mut Vec<Value>) {
        if let Some(Run { after: After::Reaction(Some((p, res, rej))), .. }) = &self.run {
            roots.extend([*p, *res, *rej]);
        }
    }
}

/// After the slice budget, a run that cannot suspend looks at the limits again after this number of steps.
const RETRY_STEPS: u64 = 1024;

impl Vm {
    /// Set the step limit. 0 means no limit.
    pub fn set_step_limit(&mut self, steps: u64) {
        self.step_limit = steps;
        self.update_step_stop();
    }

    /// The step limit. 0 means no limit.
    pub fn step_limit(&self) -> u64 {
        self.step_limit
    }

    fn update_step_stop(&mut self) {
        let limit = if self.step_limit == 0 { u64::MAX } else { self.step_limit };
        self.step_stop = limit.min(self.slice.end);
    }

    /// Set the slice budget: the number of steps after which `call_sliced`, `run_program_sliced`,
    /// `run_jobs_sliced`, and `resume` return `RunState::Suspended`. With 0, which is the default, they do not
    /// suspend. The budget has no effect on the other functions of the VM.
    pub fn set_slice_budget(&mut self, steps: u64) {
        self.slice.budget = steps;
    }

    /// True while the VM keeps a suspended run. The VM then refuses each other run (`EngineError::Suspended`):
    /// the host calls `resume` until the run is done, or it calls `cancel_suspended`.
    pub fn is_suspended(&self) -> bool {
        self.slice.suspended
    }

    /// The error of a run that starts while another run is suspended. A script cannot catch it.
    #[cold]
    pub(crate) fn refuse_run<T>(&mut self) -> JsResult<T> {
        self.fatal = Some(EngineError::Suspended);
        Err(Value::EMPTY)
    }

    /// The steps are more than `step_stop` at a safepoint, and the step limit permits more steps.
    pub(crate) fn slice_over(&mut self, entry: usize) -> Over {
        if self.steps <= self.slice.end {
            // The value was old.
            self.update_step_stop();
            return Over::Go;
        }
        if self.native_depth == 0 && self.slice.run.as_ref().is_some_and(|r| r.entry == Some(entry)) {
            self.slice.suspended = true;
            return Over::Suspend;
        }
        // A native function is between the host and this run of the interpreter. The run goes on, and it looks
        // again after some steps: the step limit can end it.
        let limit = if self.step_limit == 0 { u64::MAX } else { self.step_limit };
        self.step_stop = limit.min(self.steps.saturating_add(RETRY_STEPS));
        Over::Go
    }

    /// True if a call from the host can be a run that can suspend.
    fn can_slice(&self) -> bool {
        self.slice.budget != 0 && self.native_depth == 0 && self.slice.run.is_none()
    }

    /// A closure of the current realm: the interpreter runs it without a native function around it.
    fn plain_closure(&self, f: Value) -> Option<crate::value::ObjId> {
        let o = f.as_obj()?;
        let ob = self.heap.obj(o);
        (ob.realm == self.heap.realm_id && matches!(ob.kind, ObjectKind::Closure(_))).then_some(o)
    }

    /// Push the frame of a call of the closure `f` as the entry frame of a run.
    fn push_call(&mut self, f: crate::value::ObjId, this: Value, args: &[Value]) -> JsResult<()> {
        let base = self.stack_top();
        if self.stack.len() < base + args.len() {
            self.grow_stack(base + args.len())?;
        }
        self.stack[base..base + args.len()].copy_from_slice(args);
        self.push_frame(f, this, Value::UNDEFINED, base, args.len(), 0, true, false)
    }

    /// Call a function from the host as a run that can suspend. The call is `Vm::call` if the slice budget is 0,
    /// if a native function runs, or if `f` is not a closure of the current realm.
    ///
    /// The run suspends at a safepoint (a call or a backward jump) of the interpreter after the slice budget,
    /// if only frames of the interpreter are between the host and the safepoint. In a callback of a native
    /// function (`Array.prototype.map`, a getter, a generator) the run goes on to the next safepoint outside of
    /// the native function. The step limit counts the steps of all slices, and it is the only limit there.
    ///
    /// The arguments and the frames of a suspended run are roots. The result is not a root.
    pub fn call_sliced(&mut self, f: Value, this: Value, args: &[Value]) -> JsResult<RunState> {
        if self.slice.suspended {
            return self.refuse_run();
        }
        let closure = self.plain_closure(f).filter(|_| self.can_slice());
        let Some(o) = closure else { return self.call(f, this, args).map(RunState::Done) };
        self.push_call(o, this, args)?;
        self.slice.run = Some(Run { entry: Some(self.frames.len() - 1), after: After::Host, jobs: false });
        self.slice_run()
    }

    /// Run a compiled script as a run that can suspend (see `call_sliced`).
    pub fn run_program_sliced(&mut self, proto: std::rc::Rc<crate::bytecode::FunctionProto>) -> JsResult<RunState> {
        if !self.can_slice() || self.slice.suspended {
            return self.run_program(proto).map(RunState::Done);
        }
        self.push_program(proto)?;
        self.slice.run = Some(Run { entry: Some(self.frames.len() - 1), after: After::Host, jobs: false });
        self.slice_run()
    }

    /// Run the promise jobs as a run that can suspend. The run suspends between two jobs, and in a job as
    /// `call_sliced` does: in the handler of a reaction that is a closure of the current realm, and in an async
    /// function that continues after an `await`. `RunState::Done` says that the queue is empty.
    pub fn run_jobs_sliced(&mut self) -> JsResult<RunState> {
        if self.slice.suspended {
            return self.refuse_run();
        }
        if !self.can_slice() {
            return promise::run_jobs(self).map(|_| RunState::Done(Value::UNDEFINED));
        }
        self.slice.run = Some(Run { entry: None, after: After::Host, jobs: true });
        self.slice_run()
    }

    /// Continue the suspended run for one more slice. Without a suspended run, the result is `Done(undefined)`.
    pub fn resume(&mut self) -> JsResult<RunState> {
        if !self.slice.suspended {
            return Ok(RunState::Done(Value::UNDEFINED));
        }
        self.slice.suspended = false;
        self.slice_run()
    }

    /// Drop the suspended run: its frames go away, and the async functions in them do not continue. If the run
    /// was `run_jobs_sliced`, the jobs that wait go away too, as they do after an error that no script can catch.
    pub fn cancel_suspended(&mut self) {
        if !std::mem::take(&mut self.slice.suspended) {
            return;
        }
        let Some(run) = self.slice.run.take() else { return };
        if let Some(entry) = run.entry {
            self.drop_frames(entry);
        }
        if run.jobs {
            self.jobs.clear();
        }
    }

    /// One slice of the run in `slice.run`.
    fn slice_run(&mut self) -> JsResult<RunState> {
        self.slice.end = self.steps.saturating_add(self.slice.budget);
        self.update_step_stop();
        let r = self.slice_steps();
        self.slice.end = u64::MAX;
        self.update_step_stop();
        if !self.slice.suspended {
            self.slice.run = None;
        }
        if r.is_err() {
            // An error that no script can catch ends the jobs, as in `run_jobs`.
            if self.fatal.is_some() {
                self.jobs.clear();
            }
        }
        r
    }

    fn slice_steps(&mut self) -> JsResult<RunState> {
        loop {
            let run = self.slice.run.as_ref().expect("a slice has a run");
            if let Some(entry) = run.entry {
                let r = self.run_from(entry);
                if self.slice.suspended {
                    return Ok(RunState::Suspended);
                }
                let run = self.slice.run.as_mut().expect("a slice has a run");
                run.entry = None;
                match std::mem::replace(&mut run.after, After::Host) {
                    After::Host if !run.jobs => return r.map(RunState::Done),
                    After::Host => unreachable!("a run of a job has a job"),
                    // The calls of the resolving functions are native code: no full collection runs in them.
                    After::Reaction(cap) => {
                        self.native_depth += 1;
                        let done = promise::finish_reaction(self, cap, r);
                        self.native_depth -= 1;
                        done?;
                    }
                    After::AsyncStep => {
                        r?;
                    }
                }
            }
            // Between two jobs. No script runs: the WeakRef targets of the last job are not kept any more.
            self.clear_kept_objects();
            if self.maybe_gc() {
                // The heap is full after the collection: `fatal` has the error.
                return Err(Value::EMPTY);
            }
            if self.jobs.is_empty() {
                return Ok(RunState::Done(Value::UNDEFINED));
            }
            if self.steps > self.slice.end {
                self.slice.suspended = true;
                return Ok(RunState::Suspended);
            }
            let job = self.jobs.pop_front().expect("the queue has a job");
            self.start_job(job)?;
        }
    }

    /// Start a job. A job that is a call of a closure, or a step of an async function, becomes the run that can
    /// suspend. Each other job runs to its end here.
    fn start_job(&mut self, job: Job) -> JsResult<()> {
        if let Job::Reaction { reaction, arg } = &job {
            let (reaction, arg) = (*reaction, *arg);
            let here = |vm: &Vm, o: crate::value::ObjId| vm.heap.obj(o).realm == vm.heap.realm_id;
            if let Some(f) = self.plain_closure(reaction.handler) {
                let run = self.slice.run.as_mut().expect("a slice has a run");
                // The capability is a root from here on.
                run.after = After::Reaction(reaction.cap);
                match self.push_call(f, Value::UNDEFINED, &[arg]) {
                    Ok(()) => self.slice.run.as_mut().expect("a slice has a run").entry = Some(self.frames.len() - 1),
                    Err(e) => {
                        self.slice.run.as_mut().expect("a slice has a run").after = After::Host;
                        self.native_depth += 1;
                        let done = promise::finish_reaction(self, reaction.cap, Err(e));
                        self.native_depth -= 1;
                        done?;
                    }
                }
                return Ok(());
            }
            if let Some(gen) = promise::awaiting_frame(self, reaction.handler).filter(|g| here(self, *g)) {
                if self.gen_push(gen, if reaction.is_reject { 2 } else { 0 }, arg, true).is_ok() {
                    let run = self.slice.run.as_mut().expect("a slice has a run");
                    run.after = After::AsyncStep;
                    run.entry = Some(self.frames.len() - 1);
                    return Ok(());
                }
                // The frame stack is full: `async_resume` rejects the promise of the function.
            }
        }
        promise::run_job_now(self, job)
    }
}
