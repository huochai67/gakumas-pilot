//! Embedded Lua 5.4 async coroutine runtime (`mlua`) with hot-reloadable script discovery,
//! live snippet execution, and guarded `pilot` API bindings.

pub mod host;
pub mod watcher;

pub use host::{LuaRunOutput, LuaRunner, ScriptEntry};
pub use watcher::ScriptWatcher;
