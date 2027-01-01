//! Gloria: a web browser engine. This crate is the library. The host supplies text, paint, network, and clock.
//!
//! The design is in docs/browser-design.md.

/// The stack guard of the engine (`gloria_js::guard`). The browser half counts the checks that stopped a recursion:
/// a result that the guard cut must not stay after the pass that made it (`layout::kept`).
pub mod guard {
    pub use gloria_js::guard::*;
    use std::cell::Cell;

    thread_local! {
        static STOPS: Cell<u64> = const { Cell::new(0) };
    }

    /// `gloria_js::guard::stack_low`, with a count of the true results.
    #[inline(always)]
    pub fn stack_low() -> bool {
        if gloria_js::guard::stack_low() {
            STOPS.with(|s| s.set(s.get().wrapping_add(1)));
            return true;
        }
        false
    }

    /// The number of the checks on this thread that found the stack low.
    pub(crate) fn stops() -> u64 {
        STOPS.with(Cell::get)
    }
}

pub mod animate;
mod animated;
mod ascii;
mod bars;
pub mod bidi;
pub mod brotli;
mod broadcast;
pub mod budget;
mod count;
pub mod canvas;
pub(crate) mod crypto;
mod csp;
pub mod css;
pub mod deflate;
pub mod direction;
pub mod dom;
mod editing;
pub mod filter;
pub mod download;
pub mod find;
pub mod font;
pub mod forms;
pub mod frames;
mod fullscreen;
pub mod geom;
mod highlight;
pub mod host;
pub mod html;
mod ico;
pub mod icons;
pub mod idb;
pub mod image;
pub mod js;
mod keepalive;
mod lazy;
pub mod input;
mod joint;
pub mod layout;
pub mod linebreak;
mod locks;
mod matrix;
pub mod media;
mod metrics;
mod scroll;
pub mod microsyntax;
pub mod navigate;
pub mod net;
mod sanitizer;
pub mod paint;
pub mod shape;
pub mod shown;
pub mod srcset;
pub mod page;
mod pictures;
mod policy;
mod preflight;
mod script_time;
#[cfg(test)]
mod sheet_memory;
mod sockets;
pub mod storage;
pub mod style;
pub mod svg;
mod theme;
mod toplayer;
pub mod visual;
mod webp;
pub mod worker;
mod worker_task;
pub(crate) mod xpath;
mod resource_timing;
pub mod woff2;
pub mod writing;
#[doc(hidden)]
pub mod work;
pub mod xml;
pub mod zoom;
