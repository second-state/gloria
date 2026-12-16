//! The timing model of Web Animations, Level 1: the timing of an effect (section 4.8) and the playback of an
//! animation (section 4.4). The functions here have no state of the page. All times are in milliseconds.

use crate::style::{AnimationDirection, Easing};

/// The fill mode of an effect. `Auto` is `None` for a keyframe effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fill {
    None,
    Forwards,
    Backwards,
    Both,
    Auto,
}

/// The timing properties of an effect (`EffectTiming`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Timing {
    pub delay: f64,
    pub end_delay: f64,
    pub fill: Fill,
    pub iteration_start: f64,
    pub iterations: f64,
    /// `None` is `auto`: 0 for a keyframe effect.
    pub duration: Option<f64>,
    pub direction: AnimationDirection,
    pub easing: Easing,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            delay: 0.0,
            end_delay: 0.0,
            fill: Fill::Auto,
            iteration_start: 0.0,
            iterations: 1.0,
            duration: None,
            direction: AnimationDirection::Normal,
            easing: Easing::Linear,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// The local time is not resolved.
    Idle,
    Before,
    Active,
    After,
}

/// The calculated timing of an effect at one local time (`ComputedEffectTiming`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Computed {
    pub phase: Phase,
    /// The transformed progress. `None`: the effect is not in effect.
    pub progress: Option<f64>,
    pub iteration: Option<f64>,
    /// The progress before the timing function of the effect, and true if it gets smaller with the local time.
    pub directed: f64,
    pub reversed: bool,
}

impl Timing {
    pub fn duration(&self) -> f64 {
        self.duration.unwrap_or(0.0)
    }

    pub fn active_duration(&self) -> f64 {
        let d = self.duration();
        if d == 0.0 || self.iterations == 0.0 {
            0.0
        } else {
            d * self.iterations
        }
    }

    pub fn end_time(&self) -> f64 {
        (self.delay + self.active_duration() + self.end_delay).max(0.0)
    }

    pub fn phase(&self, local: Option<f64>, rate: f64) -> Phase {
        let Some(local) = local else { return Phase::Idle };
        let end = self.end_time();
        let before = self.delay.min(end);
        let after = (self.delay + self.active_duration()).min(end);
        if local < before || (rate < 0.0 && local == before) {
            Phase::Before
        } else if local > after || (rate >= 0.0 && local == after) {
            Phase::After
        } else {
            Phase::Active
        }
    }

    /// The calculated timing at the local time `local` of an animation with the playback rate `rate`.
    pub fn compute(&self, local: Option<f64>, rate: f64) -> Computed {
        let phase = self.phase(local, rate);
        let none = Computed { phase, progress: None, iteration: None, directed: 0.0, reversed: false };
        let Some(local) = local else { return none };
        let active_duration = self.active_duration();
        let fill = if self.fill == Fill::Auto { Fill::None } else { self.fill };
        let active = match phase {
            Phase::Before if matches!(fill, Fill::Backwards | Fill::Both) => (local - self.delay).max(0.0),
            Phase::Active => local - self.delay,
            Phase::After if matches!(fill, Fill::Forwards | Fill::Both) => (local - self.delay).min(active_duration).max(0.0),
            _ => return none,
        };
        let duration = self.duration();
        let overall = if duration == 0.0 {
            if phase == Phase::Before {
                0.0
            } else {
                self.iterations
            }
        } else {
            active / duration
        } + self.iteration_start;
        let mut simple = if overall.is_infinite() { self.iteration_start % 1.0 } else { overall % 1.0 };
        if simple == 0.0 && matches!(phase, Phase::Active | Phase::After) && active == active_duration && self.iterations != 0.0 {
            simple = 1.0;
        }
        let iteration = if phase == Phase::After && self.iterations.is_infinite() {
            f64::INFINITY
        } else if simple == 1.0 {
            overall.floor() - 1.0
        } else {
            overall.floor()
        };
        let odd = iteration.is_finite() && iteration % 2.0 != 0.0;
        let reversed = match self.direction {
            AnimationDirection::Normal => false,
            AnimationDirection::Reverse => true,
            // An iteration without an end counts as even.
            AnimationDirection::Alternate => odd,
            AnimationDirection::AlternateReverse => !odd,
        };
        let directed = if reversed { 1.0 - simple } else { simple };
        Computed { phase, progress: Some(super::ease(&self.easing, directed)), iteration: Some(iteration), directed, reversed }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pending {
    None,
    Play,
    Pause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayState {
    Idle,
    Running,
    Paused,
    Finished,
}

/// The playback state of an animation. Each function gets the time of the timeline (`None`: the animation has no
/// timeline) and the end time of the effect (0 without an effect).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Playback {
    pub start: Option<f64>,
    pub hold: Option<f64>,
    pub rate: f64,
    pub pending_rate: Option<f64>,
    pub pending: Pending,
    /// The previous current time of "update the finished state".
    pub previous: Option<f64>,
}

/// An operation that the state does not allow: the name of the DOMException.
pub(crate) type Refused = &'static str;

impl Default for Playback {
    fn default() -> Playback {
        Playback { start: None, hold: None, rate: 1.0, pending_rate: None, pending: Pending::None, previous: None }
    }
}

impl Playback {
    pub fn current(&self, tl: Option<f64>) -> Option<f64> {
        if self.hold.is_some() {
            return self.hold;
        }
        Some((tl? - self.start?) * self.rate)
    }

    fn effective_rate(&self) -> f64 {
        self.pending_rate.unwrap_or(self.rate)
    }

    pub fn state(&self, tl: Option<f64>, end: f64) -> PlayState {
        let current = self.current(tl);
        if current.is_none() && self.start.is_none() && self.pending == Pending::None {
            return PlayState::Idle;
        }
        if self.pending == Pending::Pause || (self.start.is_none() && self.pending != Pending::Play) {
            return PlayState::Paused;
        }
        let rate = self.effective_rate();
        match current {
            Some(c) if (rate > 0.0 && c >= end) || (rate < 0.0 && c <= 0.0) => PlayState::Finished,
            _ => PlayState::Running,
        }
    }

    fn apply_pending_rate(&mut self) {
        if let Some(r) = self.pending_rate.take() {
            self.rate = r;
        }
    }

    /// "Update an animation's finished state" without the notification steps.
    pub fn update_finished(&mut self, tl: Option<f64>, end: f64, did_seek: bool) {
        // The current time without the hold time, but a seek keeps its time.
        let unconstrained = match (did_seek, tl, self.start) {
            (true, _, _) => self.current(tl),
            (false, Some(t), Some(s)) => Some((t - s) * self.rate),
            _ => None,
        };
        if let (Some(u), true) = (unconstrained, self.start.is_some() && self.pending == Pending::None) {
            if self.rate > 0.0 && u >= end {
                self.hold = Some(if did_seek { u } else { self.previous.map_or(end, |p| p.max(end)) });
            } else if self.rate < 0.0 && u <= 0.0 {
                self.hold = Some(if did_seek { u } else { self.previous.map_or(0.0, |p| p.min(0.0)) });
            } else if self.rate != 0.0 {
                if let (true, Some(h), Some(t)) = (did_seek, self.hold, tl) {
                    self.start = Some(t - h / self.rate);
                }
                self.hold = None;
            }
        }
        self.previous = self.current(tl);
    }

    /// "Play an animation".
    pub fn play(&mut self, tl: Option<f64>, end: f64, auto_rewind: bool) -> Result<(), Refused> {
        let aborted_pause = self.pending == Pending::Pause;
        let mut has_pending_ready = false;
        let rate = self.effective_rate();
        let current = self.current(tl);
        if rate > 0.0 && auto_rewind && current.is_none_or(|c| c < 0.0 || c >= end) {
            self.hold = Some(0.0);
        } else if rate < 0.0 && auto_rewind && current.is_none_or(|c| c <= 0.0 || c > end) {
            if end.is_infinite() {
                return Err("InvalidStateError");
            }
            self.hold = Some(end);
        } else if rate == 0.0 && current.is_none() {
            self.hold = Some(0.0);
        }
        if self.pending != Pending::None {
            self.pending = Pending::None;
            has_pending_ready = true;
        }
        let _ = has_pending_ready;
        if self.hold.is_none() && !aborted_pause && self.pending_rate.is_none() {
            return Ok(());
        }
        if self.hold.is_some() {
            self.start = None;
        }
        self.pending = Pending::Play;
        self.update_finished(tl, end, false);
        Ok(())
    }

    /// "Pause an animation".
    pub fn pause(&mut self, tl: Option<f64>, end: f64) -> Result<(), Refused> {
        if self.pending == Pending::Pause {
            return Ok(());
        }
        if self.state(tl, end) == PlayState::Paused {
            return Ok(());
        }
        if self.current(tl).is_none() {
            if self.rate >= 0.0 {
                self.hold = Some(0.0);
            } else {
                if end.is_infinite() {
                    return Err("InvalidStateError");
                }
                self.hold = Some(end);
            }
        }
        self.pending = Pending::Pause;
        self.update_finished(tl, end, false);
        Ok(())
    }

    /// Does the pending task at the ready time `ready`. Returns false if the animation still waits: it has no
    /// timeline.
    pub fn ready(&mut self, tl: Option<f64>, end: f64) -> bool {
        let Some(ready) = tl else { return false };
        match self.pending {
            Pending::None => return true,
            Pending::Play => {
                if let Some(h) = self.hold {
                    self.apply_pending_rate();
                    if self.rate == 0.0 {
                        self.start = Some(ready);
                    } else {
                        self.start = Some(ready - h / self.rate);
                        self.hold = None;
                    }
                } else if let (Some(s), Some(_)) = (self.start, self.pending_rate) {
                    let current = (ready - s) * self.rate;
                    self.apply_pending_rate();
                    if self.rate == 0.0 {
                        self.hold = Some(current);
                        self.start = Some(ready);
                    } else {
                        self.start = Some(ready - current / self.rate);
                    }
                }
            }
            Pending::Pause => {
                if let (Some(s), None) = (self.start, self.hold) {
                    self.hold = Some((ready - s) * self.rate);
                }
                self.apply_pending_rate();
                self.start = None;
            }
        }
        self.pending = Pending::None;
        self.update_finished(tl, end, false);
        true
    }

    /// "Finish an animation".
    pub fn finish(&mut self, tl: Option<f64>, end: f64) -> Result<(), Refused> {
        let rate = self.effective_rate();
        if rate == 0.0 || (rate > 0.0 && end.is_infinite()) {
            return Err("InvalidStateError");
        }
        self.apply_pending_rate();
        let limit = if self.rate > 0.0 { end } else { 0.0 };
        self.set_current_silently(tl, limit);
        if let (None, Some(t)) = (self.start, tl) {
            self.start = Some(t - limit / self.rate);
        }
        if self.pending == Pending::Pause && self.start.is_some() {
            self.hold = None;
            self.pending = Pending::None;
        }
        if self.pending == Pending::Play && self.start.is_some() {
            self.pending = Pending::None;
        }
        self.update_finished(tl, end, true);
        Ok(())
    }

    fn set_current_silently(&mut self, tl: Option<f64>, seek: f64) {
        match (self.hold.is_some() || self.start.is_none() || tl.is_none() || self.rate == 0.0, tl) {
            (false, Some(t)) => self.start = Some(t - seek / self.rate),
            _ => self.hold = Some(seek),
        }
        if tl.is_none() {
            self.start = None;
        }
        self.previous = None;
    }

    /// The setter of `currentTime`. `None` for a resolved current time is a TypeError.
    pub fn set_current(&mut self, tl: Option<f64>, end: f64, seek: Option<f64>) -> Result<(), Refused> {
        let Some(seek) = seek else {
            return if self.current(tl).is_some() { Err("TypeError") } else { Ok(()) };
        };
        self.set_current_silently(tl, seek);
        if self.pending == Pending::Pause {
            self.hold = Some(seek);
            self.apply_pending_rate();
            self.start = None;
            self.pending = Pending::None;
        }
        self.update_finished(tl, end, true);
        Ok(())
    }

    /// The setter of `startTime`.
    pub fn set_start(&mut self, tl: Option<f64>, end: f64, start: Option<f64>) {
        if tl.is_none() && start.is_some() {
            self.hold = None;
        }
        let previous = self.current(tl);
        self.apply_pending_rate();
        self.start = start;
        if start.is_some() {
            if self.rate != 0.0 {
                self.hold = None;
            }
        } else {
            self.hold = previous;
        }
        self.pending = Pending::None;
        self.update_finished(tl, end, true);
    }

    /// The setter of `playbackRate`.
    pub fn set_rate(&mut self, tl: Option<f64>, end: f64, rate: f64) {
        self.pending_rate = None;
        let previous = self.current(tl);
        self.rate = rate;
        if let Some(p) = previous {
            let _ = self.set_current(tl, end, Some(p));
        }
    }

    /// `updatePlaybackRate`.
    pub fn update_rate(&mut self, tl: Option<f64>, end: f64, rate: f64) {
        let previous = self.state(tl, end);
        self.pending_rate = Some(rate);
        if self.pending != Pending::None {
            return;
        }
        match previous {
            PlayState::Idle | PlayState::Paused => self.apply_pending_rate(),
            PlayState::Finished => {
                let unconstrained = match (tl, self.start) {
                    (Some(t), Some(s)) => Some((t - s) * self.rate),
                    _ => None,
                };
                if let (Some(u), Some(t)) = (unconstrained, tl) {
                    self.start = if rate == 0.0 { Some(t) } else { Some(t - u / rate) };
                }
                self.apply_pending_rate();
                self.update_finished(tl, end, false);
            }
            PlayState::Running => {
                let _ = self.play(tl, end, false);
            }
        }
    }

    /// `reverse`.
    pub fn reverse(&mut self, tl: Option<f64>, end: f64) -> Result<(), Refused> {
        if tl.is_none() {
            return Err("InvalidStateError");
        }
        let original = self.pending_rate;
        self.pending_rate = Some(-self.effective_rate());
        let r = self.play(tl, end, true);
        if r.is_err() {
            self.pending_rate = original;
        }
        r
    }

    /// "Cancel an animation": the state part. Returns true if the animation was not idle.
    pub fn cancel(&mut self, tl: Option<f64>, end: f64) -> bool {
        let was = self.state(tl, end) != PlayState::Idle;
        self.pending = Pending::None;
        self.pending_rate = None;
        self.hold = None;
        self.start = None;
        self.previous = None;
        was
    }

    /// The timeline of the animation changed. `old` and `new` are the times of the two timelines.
    pub fn set_timeline(&mut self, old: Option<f64>, new: Option<f64>, end: f64) {
        if self.start.is_some() {
            self.hold = None;
        }
        let _ = old;
        self.update_finished(new, end, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(c: Computed) -> (Phase, Option<f64>, Option<f64>) {
        (c.phase, c.progress, c.iteration)
    }

    fn timing(duration: f64) -> Timing {
        Timing { duration: Some(duration), ..Timing::default() }
    }

    #[test]
    fn the_phases_and_the_progress_follow_the_local_time() {
        let t = Timing { delay: 100.0, iterations: 2.0, fill: Fill::Both, ..timing(1000.0) };
        assert_eq!(t.active_duration(), 2000.0);
        assert_eq!(t.end_time(), 2100.0);
        assert_eq!(told(t.compute(Some(50.0), 1.0)), (Phase::Before, Some(0.0), Some(0.0)));
        assert_eq!(told(t.compute(Some(600.0), 1.0)), (Phase::Active, Some(0.5), Some(0.0)));
        assert_eq!(told(t.compute(Some(1350.0), 1.0)), (Phase::Active, Some(0.25), Some(1.0)));
        assert_eq!(told(t.compute(Some(2100.0), 1.0)), (Phase::After, Some(1.0), Some(1.0)));
        assert_eq!(t.compute(None, 1.0).phase, Phase::Idle);
        let none = Timing { fill: Fill::Auto, ..t.clone() };
        assert_eq!(none.compute(Some(50.0), 1.0).progress, None);
        assert_eq!(none.compute(Some(2100.0), 1.0).progress, None);
        // At the end of the active interval a negative rate is in the active phase.
        assert_eq!(none.compute(Some(2100.0), -1.0).phase, Phase::Active);
    }

    #[test]
    fn the_direction_and_the_iteration_start_change_the_progress() {
        let t = Timing { direction: AnimationDirection::Alternate, iterations: 3.0, ..timing(100.0) };
        assert_eq!(t.compute(Some(125.0), 1.0).progress, Some(0.75));
        let t = Timing { direction: AnimationDirection::Reverse, ..timing(100.0) };
        assert_eq!(t.compute(Some(25.0), 1.0).progress, Some(0.75));
        let t = Timing { iteration_start: 0.5, fill: Fill::Both, ..timing(100.0) };
        assert_eq!(t.compute(Some(25.0), 1.0).progress, Some(0.75));
        assert_eq!(t.compute(Some(100.0), 1.0).progress, Some(0.5));
        assert_eq!(t.compute(Some(100.0), 1.0).iteration, Some(1.0));
        // A duration of zero with forwards fill is at the end.
        let t = Timing { fill: Fill::Forwards, ..Timing::default() };
        assert_eq!(told(t.compute(Some(0.0), 1.0)), (Phase::After, Some(1.0), Some(0.0)));
    }

    #[test]
    fn play_pause_and_finish_follow_the_standard() {
        let mut p = Playback::default();
        assert_eq!(p.state(Some(0.0), 1000.0), PlayState::Idle);
        p.play(Some(10.0), 1000.0, true).unwrap();
        assert_eq!(p.pending, Pending::Play);
        assert_eq!(p.current(Some(10.0)), Some(0.0));
        assert_eq!(p.state(Some(10.0), 1000.0), PlayState::Running);
        assert!(p.ready(Some(20.0), 1000.0));
        assert_eq!(p.start, Some(20.0));
        assert_eq!(p.current(Some(520.0)), Some(500.0));
        p.pause(Some(520.0), 1000.0).unwrap();
        assert_eq!(p.state(Some(520.0), 1000.0), PlayState::Paused);
        p.ready(Some(530.0), 1000.0);
        assert_eq!((p.start, p.hold), (None, Some(510.0)));
        p.play(Some(600.0), 1000.0, true).unwrap();
        p.ready(Some(600.0), 1000.0);
        assert_eq!(p.current(Some(700.0)), Some(610.0));
        p.update_finished(Some(2000.0), 1000.0, false);
        assert_eq!(p.current(Some(2000.0)), Some(1000.0));
        assert_eq!(p.state(Some(2000.0), 1000.0), PlayState::Finished);
        p.reverse(Some(2000.0), 1000.0).unwrap();
        p.ready(Some(2000.0), 1000.0);
        assert_eq!(p.rate, -1.0);
        assert_eq!(p.current(Some(2250.0)), Some(750.0));
        p.finish(Some(2250.0), 1000.0).unwrap();
        assert_eq!(p.current(Some(2250.0)), Some(0.0));
        assert!(p.cancel(Some(2250.0), 1000.0));
        assert_eq!(p.state(Some(2250.0), 1000.0), PlayState::Idle);
        assert_eq!(Playback::default().finish(Some(0.0), f64::INFINITY), Err("InvalidStateError"));
    }
}
