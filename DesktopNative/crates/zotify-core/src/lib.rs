//! Zotify's core: the Subsonic client, the play queue, shared playback with your other
//! devices, and the files they keep. No UI here.

// Callbacks are spelled out where they're stored (Rc<dyn Fn(..)>): clearer here than aliases.
#![allow(clippy::type_complexity)]

pub mod data;
pub mod dirs;
pub use zrt::flow;
pub mod playback;
pub use zrt::rt;
pub mod sync;
