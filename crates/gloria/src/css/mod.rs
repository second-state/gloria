//! CSS: values, properties, style sheets, selector matching, and the cascade.

// A value parser returns no data in its error: CSS drops a declaration that does not parse.
#![allow(clippy::result_unit_err)]

pub mod cascade;
pub mod counter;
pub mod grid;
pub(crate) mod invalidate;
pub mod properties;
pub mod select;
pub mod sheet;
pub mod ua;
pub mod values;
