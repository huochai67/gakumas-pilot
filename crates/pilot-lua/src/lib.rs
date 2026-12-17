//! Embedded Lua 5.4 async coroutine runtime (`mlua`) with hot-reloadable script discovery,
//! per-task JSON configuration, offline strategy evaluation and guarded game operations.

pub mod config_store;
pub mod host;
pub mod watcher;

pub use config_store::{validate_namespace, ScriptConfigStore};
pub use host::{
    ConfigFieldOption, ConfigFieldSchema, LuaRunOutput, LuaRunner, RunApproval, ScriptEntry, ScriptManifest,
};
pub use watcher::ScriptWatcher;
