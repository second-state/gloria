//! The joint session history of a page (HTML Standard, section 7.4.1, "Session history"): the steps of the top frame and
//! of its frames in one list. Each frame keeps its own entries (`NavState::entries`), and each entry has a step
//! (`HistoryEntry::step`). The entry of a frame for a step is its newest entry that is not newer than the step. The
//! current step is the newest step of the current entries.
//!
//! - A new entry of any frame removes the entries of all frames after the current step, and it gets the next step. The
//!   first entry of a frame gets the current step: a new frame does not add a step.
//! - `history.back()` in any document, and `Page::go_back`, go to the step before the current step: the top frame, a
//!   frame, or more than one frame goes to another entry (`Page::apply_step`).
//! - `history.length` is the number of steps. `navigation.entries()` stays the list of the frame.
//! - A frame that goes away with its `iframe` element takes its steps away. A frame whose parent document goes away
//!   keeps its entries in the entry of that document (`Page::saved`), and a traversal back to the document gives them
//!   to the frame with the same name (`navigate::FrameName`). A frame that a script made keeps no entries.

use crate::navigate::{remove_from, FrameName, NavStart, NavState, SavedFrame, MAX_HISTORY_ENTRIES};
use crate::page::Page;
use std::rc::Rc;

/// The largest number of bytes of the URLs of the entries of the frames of the documents that went away. Each frame keeps
/// at most `MAX_HISTORY_TEXT_BYTES` of URLs, but a page can save many frames.
const MAX_SAVED_TEXT_BYTES: usize = 8 << 20;

impl Page {
    /// The session history of each frame that has one, with the id of the frame.
    fn live_histories(&self) -> impl Iterator<Item = (u32, &NavState)> {
        std::iter::once((self.frame, &self.nav)).chain(self.sides.iter().map(|(id, (_, nav))| (*id, nav))).filter(|(_, nav)| !nav.entries.is_empty())
    }

    /// The current step: the newest step of the current entries of the frames.
    pub(crate) fn current_step(&self) -> u64 {
        self.live_histories().map(|(_, nav)| nav.entries[nav.index].step).max().unwrap_or(0)
    }

    /// The steps of the joint session history, the oldest first: the steps of the entries of the frames, and of the
    /// saved entries that an entry names.
    pub(crate) fn joint_steps(&self) -> Vec<u64> {
        let mut steps = Vec::new();
        let mut names = Vec::new();
        for (_, nav) in self.live_histories() {
            steps.extend(nav.entries.iter().map(|e| e.step));
            names.extend(nav.entries.iter().map(|e| e.saved).filter(|n| *n != 0));
        }
        let mut seen = std::collections::HashSet::new();
        while let Some(n) = names.pop() {
            let Some(list) = self.saved.get(&n).filter(|_| seen.insert(n)) else { continue };
            for e in list.iter().flat_map(|f| f.entries.iter()) {
                steps.push(e.step);
                if e.saved != 0 {
                    names.push(e.saved);
                }
            }
        }
        steps.sort_unstable();
        steps.dedup();
        steps
    }

    /// The number of steps (`history.length`) and the place of the current step in them.
    pub(crate) fn joint_place(&self) -> (usize, usize) {
        let steps = self.joint_steps();
        let current = self.current_step();
        (steps.len(), steps.iter().rposition(|s| *s <= current).unwrap_or(0))
    }

    /// Removes the entries of all frames after the step (HTML Standard, "clear the forward session history").
    pub(crate) fn clear_forward(&mut self, step: u64) {
        let gone = |_: usize, e: &crate::navigate::HistoryEntry| e.step > step;
        remove_from(&mut self.nav, &mut self.later, self.frame, gone);
        for (id, (_, nav)) in self.sides.iter_mut() {
            remove_from(nav, &mut self.later, *id, gone);
        }
        for list in self.saved.values_mut() {
            for frame in list.iter_mut() {
                frame.entries.retain(|e| e.step <= step);
                frame.index = frame.index.min(frame.entries.len().saturating_sub(1));
            }
            list.retain(|f| !f.entries.is_empty());
        }
        self.collect_saved();
    }

    /// Removes the oldest steps above `MAX_HISTORY_ENTRIES`. A frame whose oldest entry has the oldest step and that has
    /// no entry for the next step keeps the entry for that step.
    pub(crate) fn limit_steps(&mut self) {
        loop {
            let steps = self.joint_steps();
            if steps.len() <= MAX_HISTORY_ENTRIES {
                return;
            }
            let (oldest, next) = (steps[0], steps[1]);
            let gone = |i: usize, e: &crate::navigate::HistoryEntry| i == 0 && e.step == oldest;
            let mut navs: Vec<(u32, &mut NavState)> = vec![(self.frame, &mut self.nav)];
            navs.extend(self.sides.iter_mut().map(|(id, (_, nav))| (*id, nav)));
            for (id, nav) in navs {
                match nav.entries.get(1) {
                    Some(second) if nav.entries[0].step == oldest && second.step <= next => remove_from(nav, &mut self.later, id, gone),
                    _ if nav.entries.first().is_some_and(|e| e.step == oldest) => {
                        nav.changed = true;
                        Rc::make_mut(&mut nav.entries[0]).step = next;
                    }
                    _ => {}
                }
            }
            for frame in self.saved.values_mut().flatten() {
                match frame.entries.get(1) {
                    Some(second) if frame.entries[0].step == oldest && second.step <= next => {
                        frame.entries.remove(0);
                        frame.index = frame.index.saturating_sub(1);
                    }
                    _ if frame.entries.first().is_some_and(|e| e.step == oldest) => Rc::make_mut(&mut frame.entries[0]).step = next,
                    _ => {}
                }
            }
            self.collect_saved();
        }
    }

    /// Forgets the saved session histories that no entry names.
    pub(crate) fn collect_saved(&mut self) {
        if self.saved.is_empty() {
            return;
        }
        let mut reached: Vec<u64> = self.live_histories().flat_map(|(_, nav)| nav.entries.iter()).map(|e| e.saved).filter(|n| *n != 0).collect();
        let mut kept = std::collections::HashMap::new();
        while let Some(n) = reached.pop() {
            if let Some(list) = self.saved.remove(&n) {
                reached.extend(list.iter().flat_map(|f| f.entries.iter()).map(|e| e.saved).filter(|n| *n != 0));
                kept.insert(n, list);
            }
        }
        self.saved = kept;
    }

    /// Keeps the session histories of the frames of the document of the current frame in its current entry: the
    /// document goes away. The frames in a frame go into the entry of that frame first.
    pub(crate) fn save_children(&mut self) {
        let me = self.frame;
        if self.nav.entries.is_empty() {
            return;
        }
        let mut frames: Vec<(usize, u32, u32, FrameName)> = self
            .c
            .frames
            .iter()
            .filter(|f| f.parent == me || self.c.ancestors(f.id).contains(&me))
            .filter_map(|f| Some((self.c.ancestors(f.id).len(), f.id, f.parent, f.history_name.clone()?)))
            .collect();
        // The deepest frames first: a frame takes the lists of its frames with it.
        frames.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut lists: std::collections::HashMap<u32, Vec<SavedFrame>> = std::collections::HashMap::new();
        for (_, id, parent, name) in frames {
            let children = lists.remove(&id).unwrap_or_default();
            let Some((_, nav)) = self.sides.get_mut(&id).filter(|(_, nav)| !nav.entries.is_empty()) else { continue };
            if !children.is_empty() {
                let n = self.next_saved;
                self.next_saved += 1;
                nav.changed = true;
                let index = nav.index;
                Rc::make_mut(&mut nav.entries[index]).saved = n;
                self.saved.insert(n, children);
            }
            let saved = nav.save(name);
            lists.entry(parent).or_default().push(saved);
        }
        let list = lists.remove(&me).unwrap_or_default();
        let index = self.nav.index;
        self.nav.changed = true;
        let entry = Rc::make_mut(&mut self.nav.entries[index]);
        entry.saved = 0;
        if !list.is_empty() {
            let n = self.next_saved;
            self.next_saved += 1;
            entry.saved = n;
            self.saved.insert(n, list);
        }
        self.collect_saved();
        self.limit_saved();
    }

    /// Forgets the oldest saved session histories while their URLs have more than `MAX_SAVED_TEXT_BYTES`.
    fn limit_saved(&mut self) {
        let bytes = |list: &Vec<SavedFrame>| list.iter().flat_map(|f| f.entries.iter()).map(|e| e.url.len() + e.referrer.len()).sum::<usize>();
        let mut total: usize = self.saved.values().map(bytes).sum();
        while total > MAX_SAVED_TEXT_BYTES {
            let Some(&oldest) = self.saved.keys().min() else { break };
            self.saved.remove(&oldest);
            // The lists that only the removed list named go too.
            self.collect_saved();
            total = self.saved.values().map(bytes).sum();
        }
    }

    /// Gives a new frame of the current document the session history that its slot had when a traversal made the
    /// document again. The result is the URL and the index of the entry to load, or `None` if the frame loads its `src`.
    pub(crate) fn restore_frame(&mut self, id: u32) -> Option<(String, usize)> {
        let name = self.c.frames.iter().find(|f| f.id == id)?.history_name.as_ref()?;
        let n = self.nav.entries.get(self.nav.index)?.saved;
        let list = self.saved.get_mut(&n)?;
        let at = list.iter().position(|f| f.name == *name)?;
        let mut frame = list.remove(at);
        frame.index = self.nav.restore_step.and_then(|step| frame.entries.iter().rposition(|e| e.step <= step)).unwrap_or(frame.index);
        let url = frame.entries.get(frame.index)?.url.clone();
        // The page loads only a document of the network again: the first document of a frame is the document of its element.
        if url.starts_with("about:") || !self.sides.get(&id).is_none_or(|(_, nav)| nav.entries.is_empty()) {
            return None;
        }
        let index = frame.index;
        self.sides.entry(id).or_insert_with(|| (crate::input::InputState::new(), NavState::new())).1.restore(frame);
        Some((url, index))
    }

    /// Goes to a step of the joint session history (HTML Standard, "apply the history step"). Each frame goes to its
    /// entry for the step, the top frame first; a frame in a frame that gets another document goes away with it.
    /// `initiator` is the current frame if its script asked, or `None` for the host: a frame with the `sandbox`
    /// attribute changes only itself, its frames, and, if the attribute permits it, the top frame.
    pub(crate) fn apply_step(&mut self, step: u64, start: NavStart, initiator: Option<u32>) {
        let mut plan: Vec<(u32, usize)> = Vec::new();
        let mut crossing: Vec<u32> = Vec::new();
        for id in self.frame_ids() {
            if self.c.ancestors(id).iter().any(|a| crossing.contains(a)) {
                continue;
            }
            let Some(nav) = (if id == self.frame { Some(&self.nav) } else { self.sides.get(&id).map(|s| &s.1) }) else { continue };
            let Some(index) = nav.index_for(step).filter(|i| *i != nav.index && !nav.entries.is_empty()) else { continue };
            if nav.entries[index].document != nav.entries[nav.index].document {
                crossing.push(id);
            }
            plan.push((id, index));
        }
        if initiator.is_some() {
            if let Some((id, _)) = plan.iter().find(|(id, _)| !self.may_traverse(*id)) {
                self.c.log(crate::page::LogLevel::Warn, format!("The page did not traverse the session history: the sandbox attribute of the frame does not allow a change of frame {id}."));
                return;
            }
        }
        for (id, index) in plan {
            // The document that asked had its `navigate` event already.
            let start = NavStart { announced: start.announced && Some(id) == initiator, ..start.clone() };
            self.in_frame(id, |page| {
                if index >= page.nav.entries.len() {
                    return;
                }
                page.nav.restore_step = Some(step);
                page.traverse(index, start);
            });
        }
    }

    /// True if the `sandbox` attribute of the current frame permits its document to change the entry of a frame (HTML
    /// Standard, "allowed by sandboxing to navigate"): the frame itself, its frames, and the top frame if the attribute
    /// has `allow-top-navigation`, or `allow-top-navigation-by-user-activation` and the user did something a short time
    /// ago. There is no check of the origin for a traversal.
    fn may_traverse(&self, to: u32) -> bool {
        let me = self.frame;
        let sandbox = self.c.sandbox;
        if to == me || self.c.ancestors(to).contains(&me) || !sandbox.present {
            return true;
        }
        let active = self.c.hosts.clock.now() - self.c.activated <= crate::page::ACTIVATION_MS;
        to == 0 && !sandbox.top_navigation && (!sandbox.top_with_activation || active)
    }
}
