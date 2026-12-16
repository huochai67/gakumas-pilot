use std::path::PathBuf;

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::broadcast;
use tracing::warn;

use pilot_core::{PilotError, PilotResult};

/// Watches the local `scripts/` directory so Tauri GUI & CLI immediately reflect edited Lua files.
pub struct ScriptWatcher {
    _watcher: RecommendedWatcher,
    tx: broadcast::Sender<String>,
}

impl ScriptWatcher {
    pub fn watch(scripts_dir: PathBuf) -> PilotResult<Self> {
        std::fs::create_dir_all(&scripts_dir)?;
        let (tx, _) = broadcast::channel(64);
        let tx_clone = tx.clone();

        let mut watcher = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| match res {
                Ok(ev) if ev.kind.is_access() => {}
                Ok(ev) => {
                    for p in ev.paths {
                        if p.extension().and_then(|e| e.to_str()) == Some("lua") {
                            let _ = tx_clone.send(p.display().to_string());
                        }
                    }
                }
                Err(e) => warn!("script watcher error: {e}"),
            },
            Config::default(),
        )
        .map_err(|e| PilotError::Other(format!("init script watcher: {e}")))?;

        watcher
            .watch(&scripts_dir, RecursiveMode::Recursive)
            .map_err(|e| PilotError::Other(format!("watch {}: {e}", scripts_dir.display())))?;

        Ok(Self {
            _watcher: watcher,
            tx,
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.tx.subscribe()
    }
}
