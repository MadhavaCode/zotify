//! The main-thread executor ([rt]) and observable state ([flow]) shared by the UI engine and
//! Zotify's core.

// Callbacks are spelled out where they're stored (Rc<dyn Fn(..)>): clearer here than aliases.
#![allow(clippy::type_complexity)]

pub mod flow;
pub mod rt;
