//! Application state: the timeline store, undo/redo history, and the cached
//! survival evaluation. Plain values owned by the caller -- no globals, no
//! subscriptions. The caller drives them after each change (see each module).

pub mod clipboard;
pub mod evaluation;
pub mod history;
pub mod timeline_store;
