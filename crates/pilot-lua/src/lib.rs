//! Embedded Lua 5.4 async coroutine runtime (`mlua`) with hot-reloadable script discovery,
//! managed per-namespace JSON configuration, declarative schema/SDUI introspection,
//! live snippet execution, and guarded `pilot` API bindings.

pub mod config_store;
pub mod host;
pub mod watcher;

pub use config_store::{validate_namespace, ScriptConfigStore};
pub use host::{
    ConfigFieldOption, ConfigFieldSchema, LuaRunOutput, LuaRunner, ScriptEntry, ScriptManifest,
    ScriptUiDescriptor, UiActionOutput,
};
pub use watcher::ScriptWatcher;
