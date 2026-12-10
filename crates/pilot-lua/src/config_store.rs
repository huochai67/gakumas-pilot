use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pilot_core::{PilotError, PilotResult};
use serde_json::{Map, Value};

const MAX_CONFIG_BYTES: usize = 1024 * 1024; // 1 MiB safety cap per namespace
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Managed per-namespace JSON configuration store (`config/<namespace>.json`).
///
/// Guarantees:
/// - Strict namespace validation (`[a-zA-Z0-9._-]`, no path traversal, isolated from `pilot.toml`).
/// - Atomic writes (`tmp` + rename) with a 1 MiB size cap.
/// - Deep object merge (`defaults` <- persisted file <- transient `args_override`),
///   auto-materializing missing files or newly added default keys while preserving user edits.
#[derive(Debug, Clone)]
pub struct ScriptConfigStore {
    root_dir: PathBuf,
}

impl ScriptConfigStore {
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Validates a config namespace and returns its canonical path inside `root_dir`.
    pub fn path_for(&self, namespace: &str) -> PilotResult<PathBuf> {
        validate_namespace(namespace)?;
        Ok(self.root_dir.join(format!("{namespace}.json")))
    }

    pub fn exists(&self, namespace: &str) -> PilotResult<bool> {
        Ok(self.path_for(namespace)?.exists())
    }

    /// Lists all persisted config namespaces sorted alphabetically.
    pub fn list(&self) -> PilotResult<Vec<String>> {
        let mut names = Vec::new();
        if !self.root_dir.exists() {
            return Ok(names);
        }
        for entry in fs::read_dir(&self.root_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if validate_namespace(stem).is_ok() {
                        names.push(stem.to_string());
                    }
                }
            }
        }
        names.sort();
        Ok(names)
    }

    /// Reads the raw persisted JSON for `namespace`, or `None` if no file exists yet.
    pub fn load_raw(&self, namespace: &str) -> PilotResult<Option<Value>> {
        let path = self.path_for(namespace)?;
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)?;
        let val: Value = serde_json::from_str(&text).map_err(|e| {
            PilotError::Other(format!(
                "invalid JSON in script config {}: {e}",
                path.display()
            ))
        })?;
        Ok(Some(val))
    }

    /// Atomically persists `value` to `config/<namespace>.json`.
    pub fn save(&self, namespace: &str, value: &Value) -> PilotResult<()> {
        let path = self.path_for(namespace)?;
        let serialized = serde_json::to_string_pretty(value)
            .map_err(|e| PilotError::Other(format!("serialize config '{namespace}': {e}")))?;
        if serialized.len() > MAX_CONFIG_BYTES {
            return Err(PilotError::Other(format!(
                "config '{namespace}' exceeds max size ({} > {MAX_CONFIG_BYTES} bytes)",
                serialized.len()
            )));
        }
        fs::create_dir_all(&self.root_dir)?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self
            .root_dir
            .join(format!(".{namespace}.{}.{seq}.tmp", std::process::id()));
        fs::write(&tmp_path, serialized.as_bytes())?;
        // On Windows, `fs::rename` fails if the target exists in some environments unless replaced;
        // fall back cleanly if needed.
        if fs::rename(&tmp_path, &path).is_err() {
            let _ = fs::remove_file(&path);
            fs::rename(&tmp_path, &path)?;
        }
        Ok(())
    }

    /// Deep-merges `partial` into the existing config (creating it if absent) and saves to disk.
    pub fn patch(&self, namespace: &str, partial: &Value) -> PilotResult<Value> {
        let mut base = self
            .load_raw(namespace)?
            .unwrap_or_else(|| Value::Object(Map::new()));
        deep_overlay(&mut base, partial);
        self.save(namespace, &base)?;
        Ok(base)
    }

    /// Deletes the persisted config file if it exists. Returns `true` if a file was removed.
    pub fn delete(&self, namespace: &str) -> PilotResult<bool> {
        let path = self.path_for(namespace)?;
        if path.exists() {
            fs::remove_file(path)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Loads config with precedence `args_override > persisted file > defaults`.
    ///
    /// - If the persisted file does not exist (and `defaults` is provided), materializes it on disk.
    /// - If `defaults` introduces new object keys absent from the persisted file, backfills those
    ///   keys onto disk while preserving all existing user values.
    /// - `args_override` is applied **in-memory only** and is never written back to disk.
    pub fn load_merged(
        &self,
        namespace: &str,
        defaults: Option<&Value>,
        args_override: Option<&Value>,
        auto_materialize: bool,
    ) -> PilotResult<Value> {
        let existing = self.load_raw(namespace)?;

        let persisted = match (defaults, existing) {
            (Some(def), None) => {
                if auto_materialize {
                    self.save(namespace, def)?;
                }
                def.clone()
            }
            (Some(def), Some(mut cur)) => {
                let added = fill_missing_defaults(&mut cur, def);
                if added && auto_materialize {
                    self.save(namespace, &cur)?;
                }
                cur
            }
            (None, Some(cur)) => cur,
            (None, None) => Value::Object(Map::new()),
        };

        let mut effective = persisted;
        if let Some(args) = args_override {
            if !args.is_null() {
                deep_overlay(&mut effective, args);
            }
        }
        Ok(effective)
    }
}

pub fn validate_namespace(namespace: &str) -> PilotResult<()> {
    if namespace.is_empty() || namespace.len() > 64 {
        return Err(PilotError::Other(format!(
            "invalid config namespace '{namespace}': length must be 1..=64"
        )));
    }
    if namespace.starts_with('.') || namespace.ends_with('.') || namespace.contains("..") {
        return Err(PilotError::Other(format!(
            "invalid config namespace '{namespace}': dots cannot lead, trail, or repeat"
        )));
    }
    if !namespace
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(PilotError::Other(format!(
            "invalid config namespace '{namespace}': only [a-zA-Z0-9._-] allowed"
        )));
    }
    Ok(())
}

/// Inserts keys present in `defaults` that are missing from `target` (recursively for objects).
/// Never overwrites existing user values (including arrays or primitives).
/// Returns `true` if `target` was modified.
fn fill_missing_defaults(target: &mut Value, defaults: &Value) -> bool {
    match (target, defaults) {
        (Value::Object(t_map), Value::Object(d_map)) => {
            let mut changed = false;
            for (k, dv) in d_map {
                match t_map.get_mut(k) {
                    Some(tv) => {
                        if fill_missing_defaults(tv, dv) {
                            changed = true;
                        }
                    }
                    None => {
                        t_map.insert(k.clone(), dv.clone());
                        changed = true;
                    }
                }
            }
            changed
        }
        _ => false,
    }
}

/// Overlays `overlay` onto `target`. Objects are recursively merged; arrays and scalars replace.
fn deep_overlay(target: &mut Value, overlay: &Value) {
    match (target, overlay) {
        (Value::Object(t_map), Value::Object(o_map)) => {
            for (k, ov) in o_map {
                match t_map.get_mut(k) {
                    Some(tv) => deep_overlay(tv, ov),
                    None => {
                        t_map.insert(k.clone(), ov.clone());
                    }
                }
            }
        }
        (t, o) => {
            *t = o.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn namespace_validation_blocks_traversal() {
        assert!(validate_namespace("daily.shop").is_ok());
        assert!(validate_namespace("produce_v2-beta").is_ok());
        assert!(validate_namespace("").is_err());
        assert!(validate_namespace("../pilot").is_err());
        assert!(validate_namespace("a/b").is_err());
        assert!(validate_namespace("a\\b").is_err());
        assert!(validate_namespace(".hidden").is_err());
        assert!(validate_namespace("daily..shop").is_err());
    }

    #[test]
    fn load_merged_auto_materializes_backfills_and_respects_precedence() {
        let tmp = std::env::temp_dir().join(format!(
            "pilot_cfg_store_test_{}_{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = ScriptConfigStore::new(&tmp);

        let defs_v1 = json!({
            "mode": "recommended",
            "whitelist": ["Note A"],
            "nested": { "a": 1, "b": true }
        });

        // 1. First load auto-materializes file
        let c1 = store
            .load_merged("daily.shop", Some(&defs_v1), None, true)
            .unwrap();
        assert_eq!(c1, defs_v1);
        assert!(store.exists("daily.shop").unwrap());

        // 2. User edits persisted file
        store
            .patch(
                "daily.shop",
                &json!({ "mode": "custom", "whitelist": ["My Item"] }),
            )
            .unwrap();

        // 3. Script v2 adds a new default key + nested key; user values preserved, new defaults backfilled
        let defs_v2 = json!({
            "mode": "recommended",
            "whitelist": ["Note A"],
            "claimFreePack": true,
            "nested": { "a": 1, "b": true, "c": 42 }
        });
        let args = json!({ "mode": "all" });
        let c2 = store
            .load_merged("daily.shop", Some(&defs_v2), Some(&args), true)
            .unwrap();
        assert_eq!(c2["mode"], "all"); // args override in-memory
        assert_eq!(c2["whitelist"], json!(["My Item"])); // user array preserved as whole
        assert_eq!(c2["claimFreePack"], true); // backfilled
        assert_eq!(c2["nested"]["c"], 42); // nested backfilled

        // 4. Verify disk file got backfilled keys WITHOUT persisting transient args override
        let raw = store.load_raw("daily.shop").unwrap().unwrap();
        assert_eq!(raw["mode"], "custom");
        assert_eq!(raw["claimFreePack"], true);
        assert_eq!(raw["nested"]["c"], 42);

        assert_eq!(store.list().unwrap(), vec!["daily.shop".to_string()]);
        assert!(store.delete("daily.shop").unwrap());
        assert!(!store.exists("daily.shop").unwrap());

        let _ = fs::remove_dir_all(&tmp);
    }
}
