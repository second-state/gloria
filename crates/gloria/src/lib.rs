//! Gloria: a web browser engine. This crate is the library. The host supplies text, paint, network, and clock.
//!
//! The design is in docs/browser-design.md.

pub use gloria_js::guard;

pub mod animate;
mod ascii;
pub mod bidi;
pub mod brotli;
mod broadcast;
pub mod budget;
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
pub mod input;
pub mod layout;
pub mod linebreak;
mod locks;
mod matrix;
mod scroll;
pub mod microsyntax;
pub mod navigate;
pub mod net;
pub mod paint;
pub mod shape;
pub mod srcset;
pub mod page;
mod policy;
mod script_time;
mod sockets;
pub mod storage;
pub mod style;
pub mod svg;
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
