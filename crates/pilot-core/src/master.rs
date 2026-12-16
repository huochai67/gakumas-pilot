use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use engine_bench::BenchMasterIndex;
use engine_core::master_pack;
use engine_core::Master;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::info;
use uuid::Uuid;

use crate::error::{PilotError, PilotResult};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MasterMeta {
    pub master_hash: Option<String>,
    pub gkmp_sha256: Option<String>,
    pub pack_path: Option<String>,
    #[serde(default)]
    pub dump_version: u32,
}

// v4 distinguishes an observed empty resource table from an incomplete AI export.
const DUMP_VERSION: u32 = 4;
const AUTO_RESOURCES: &str = "ProduceExamAutoResourceEvaluation";

// Optional for general-purpose engine packs, mandatory for new Pilot syncs.
const PILOT_TABLES: &[&str] = &[
    "ProduceStepAuditionDifficulty",
    "ProduceCustomizeItem",
    "ProduceExamAutoEvaluation",
    "ProduceExamAutoGrowEffectEvaluation",
    AUTO_RESOURCES,
];

fn sync_tables() -> impl Iterator<Item = &'static str> {
    master_pack::REQUIRED_TABLES.iter().chain(PILOT_TABLES).copied()
}

/// A separate directory per RPC: a timeout, failed export or concurrent sync
/// can never leave a table for a later attempt to pick up (including YAML).
pub(crate) struct MasterDump(PathBuf);

impl MasterDump {
    pub(crate) fn new(data_dir: &Path) -> PilotResult<Self> {
        let root = data_dir.join("master_dump");
        fs::create_dir_all(&root)?;
        let dir = fs::canonicalize(root)?.join(Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for MasterDump {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn validate_dump<'a>(report: &'a Value, live_hash: &str) -> PilotResult<&'a [Value]> {
    if live_hash.trim().is_empty() || report["masterHash"].as_str() != Some(live_hash) {
        return Err(PilotError::Master("master_dump revision differs from live masterHash".into()));
    }
    let files = report["files"].as_array()
        .ok_or_else(|| PilotError::Master("master_dump omitted files".into()))?;
    for name in sync_tables() {
        let mut matches = files.iter().filter(|file| file["table"] == name);
        let table = matches.next()
            .ok_or_else(|| PilotError::Master(format!("master_dump omitted {name}; update the bridge")))?;
        if matches.next().is_some() {
            return Err(PilotError::Master(format!("duplicate master_dump entry for {name}")));
        }
        if !table["error"].is_null() {
            return Err(PilotError::Master(format!("{name}: {}", table["error"])));
        }
        let rows = table["rows"].as_u64()
            .ok_or_else(|| PilotError::Master(format!("missing row count for {name}")))?;
        if rows == 0 && name != AUTO_RESOURCES {
            return Err(PilotError::Master(format!("empty master table {name}")));
        }
    }
    Ok(files)
}

fn replace_file(path: &Path, bytes: &[u8]) -> PilotResult<()> {
    let temp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    if let Err(e) = fs::write(&temp, bytes).and_then(|_| fs::rename(&temp, path)) {
        let _ = fs::remove_file(temp);
        return Err(e.into());
    }
    Ok(())
}

struct LoadedMaster {
    master: Arc<Master>,
    bench_index: Arc<BenchMasterIndex>,
    meta: MasterMeta,
}

/// Manages `.gkmp` MasterPack loading, caching, and automatic rebuild from bridge `master_dump`.
pub struct MasterManager {
    pack_path: PathBuf,
    meta_path: PathBuf,
    // Serialize cold loads and publication, never the work of a solver.
    cache_io: Mutex<()>,
    loaded: RwLock<Option<LoadedMaster>>,
}

impl MasterManager {
    pub fn new(pack_path: impl Into<PathBuf>) -> Self {
        let pack_path = pack_path.into();
        let meta_path = pack_path.with_extension("gkmp.meta.json");
        Self {
            pack_path,
            meta_path,
            cache_io: Mutex::new(()),
            loaded: RwLock::new(None),
        }
    }

    pub fn pack_path(&self) -> &Path {
        &self.pack_path
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded.read().unwrap().is_some()
    }

    pub fn meta(&self) -> MasterMeta {
        if let Some(ref l) = *self.loaded.read().unwrap() {
            return l.meta.clone();
        }
        self.read_meta_file().unwrap_or_default()
    }

    pub fn master(&self) -> PilotResult<Arc<Master>> {
        self.loaded
            .read()
            .unwrap()
            .as_ref()
            .map(|l| Arc::clone(&l.master))
            .ok_or_else(|| PilotError::Master("master pack not loaded".into()))
    }

    pub fn bench_index(&self) -> PilotResult<Arc<BenchMasterIndex>> {
        self.loaded
            .read()
            .unwrap()
            .as_ref()
            .map(|l| Arc::clone(&l.bench_index))
            .ok_or_else(|| PilotError::Master("master pack not loaded".into()))
    }

    pub(crate) fn contest_master(&self, expected: &str) -> PilotResult<Arc<Master>> {
        if !self.is_loaded() {
            self.load_cached()?;
        }
        // Check and clone under the same read lock, even during a concurrent
        // hot-swap. The worker holds only this immutable Arc during simulation.
        let loaded = self.loaded.read().unwrap();
        let pack = loaded.as_ref().unwrap();
        if pack.meta.dump_version != DUMP_VERSION {
            return Err(PilotError::Master(
                "contest requires an updated master pack; update the bridge and run gkpilot master-sync".into(),
            ));
        }
        if pack.meta.master_hash.as_deref() != Some(expected)
            || pack.master.master_version() != Some(expected)
        {
            return Err(PilotError::Master(format!(
                "contest snapshot masterHash {expected} does not match the loaded pack ({})",
                pack.master.master_version().unwrap_or("unknown")
            )));
        }
        Ok(Arc::clone(&pack.master))
    }

    pub fn needs_rebuild(&self, live_master_hash: &str) -> bool {
        if live_master_hash.trim().is_empty() || !self.pack_path.exists() {
            return true;
        }
        let meta = self.meta();
        meta.dump_version != DUMP_VERSION || meta.master_hash.as_deref() != Some(live_master_hash)
    }

    /// Cold-load cached `.gkmp` from disk (~50ms).
    pub fn load_cached(&self) -> PilotResult<MasterMeta> {
        let _io = self.cache_io.lock().unwrap();
        if let Some(pack) = self.loaded.read().unwrap().as_ref() {
            return Ok(pack.meta.clone());
        }
        if !self.pack_path.exists() {
            return Err(PilotError::Master(format!(
                "cached master pack not found at {}; run gkpilot master-sync",
                self.pack_path.display()
            )));
        }
        let bytes = fs::read(&self.pack_path)?;
        let header = master_pack::inspect_header(&bytes).map_err(PilotError::Master)?;
        let sha = header.sha256_hex();
        let mut meta = self.read_meta_file().unwrap_or_default();
        // Never relabel another pack with a stale sidecar, e.g. after a crash
        // between the two atomic replacements. Legacy packs remain usable by
        // the production solvers even when they predate embedded revisions.
        if meta.gkmp_sha256.as_ref().is_some_and(|s| s != &sha)
            || (meta.dump_version == DUMP_VERSION && meta.gkmp_sha256.is_none())
        {
            return Err(PilotError::Master("cached pack checksum differs from metadata; run gkpilot master-sync --force".into()));
        }
        let master = Arc::new(Master::from_bytes(&bytes).map_err(PilotError::Master)?);
        if meta.dump_version == DUMP_VERSION {
            if master.master_version().is_none() || master.master_version() != meta.master_hash.as_deref() {
                return Err(PilotError::Master("cached pack revision differs from metadata; run gkpilot master-sync --force".into()));
            }
            if let Some(name) = sync_tables().find(|&name| {
                if name == AUTO_RESOURCES { !master.has_table(name) } else { master.table(name).is_empty() }
            }) {
                return Err(PilotError::Master(format!("missing or empty cached table {name}; run gkpilot master-sync --force")));
            }
        }
        info!(path = %self.pack_path.display(), sha256 = %sha, "loaded cached .gkmp master pack");
        meta.gkmp_sha256 = Some(sha);
        meta.pack_path = Some(self.pack_path.display().to_string());
        Ok(self.install(master, meta))
    }

    /// Compile only a fresh bridge export. Its checked manifest supplies the
    /// revision embedded in the checksummed GKMP payload.
    pub(crate) fn rebuild_from_dump_dir(
        &self,
        dir: &MasterDump,
        report: &Value,
        live_hash: &str,
    ) -> PilotResult<MasterMeta> {
        let files = validate_dump(report, live_hash)?;
        fs::write(dir.path().join("manifest.json"), serde_json::to_vec(report)?)?;
        let (bytes, header) = master_pack::build_pack_bytes(dir.path(), 3).map_err(PilotError::Master)?;
        let master = Arc::new(Master::from_bytes(&bytes).map_err(PilotError::Master)?);
        if master.master_version() != Some(live_hash) {
            return Err(PilotError::Master("rebuilt pack revision differs from live masterHash".into()));
        }
        for name in sync_tables() {
            let entry = files.iter().find(|f| f["table"] == name).unwrap();
            if !master.has_table(name) || entry["rows"] != master.table(name).len() {
                return Err(PilotError::Master(format!("master_dump row count mismatch for {name}")));
            }
        }
        let meta = MasterMeta {
            master_hash: Some(live_hash.into()),
            dump_version: DUMP_VERSION,
            gkmp_sha256: Some(header.sha256_hex()),
            pack_path: Some(self.pack_path.display().to_string()),
        };
        if let Some(parent) = self.pack_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let _io = self.cache_io.lock().unwrap();
        replace_file(&self.pack_path, &bytes)?;
        replace_file(&self.meta_path, &serde_json::to_vec_pretty(&meta)?)?;
        Ok(self.install(master, meta))
    }

    fn install(&self, master: Arc<Master>, meta: MasterMeta) -> MasterMeta {
        let bench_index = Arc::new(BenchMasterIndex::build(Arc::clone(&master)));
        let old = self.loaded.write().unwrap().replace(LoadedMaster {
            master,
            bench_index,
            meta: meta.clone(),
        });
        drop(old);
        meta
    }

    fn read_meta_file(&self) -> Option<MasterMeta> {
        let bytes = fs::read(&self.meta_path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn export(root: &Path, revision: &str) -> (MasterDump, Value) {
        let dir = MasterDump::new(root).unwrap();
        let mut files = Vec::new();
        for name in sync_tables() {
            let row = if name == "ProduceCardPool" {
                json!({"id":"pool","produceCardRatios":[]})
            } else {
                json!({"id":name})
            };
            let rows = if name == AUTO_RESOURCES { vec![] } else { vec![row] };
            let table = json!({"table":name,"count":rows.len(),"data":rows});
            fs::write(dir.path().join(format!("{name}.json")), table.to_string()).unwrap();
            files.push(json!({"table":name,"rows":rows.len()}));
        }
        (dir, json!({"masterHash":revision,"files":files}))
    }

    #[test]
    fn resource_table_must_be_observed_even_when_empty() {
        let root = std::env::temp_dir().join(format!("pilot-resource-{}", Uuid::new_v4()));
        let manager = MasterManager::new(root.join("rules.gkmp"));
        let (dir, mut report) = export(&root, "current");
        let files = report["files"].as_array_mut().unwrap();
        let i = files.iter().position(|e| e["table"] == AUTO_RESOURCES).unwrap();
        let valid = files.remove(i);
        assert!(validate_dump(&report, "current").unwrap_err().to_string().contains(AUTO_RESOURCES));
        report["files"].as_array_mut().unwrap().push(json!({"table":AUTO_RESOURCES,"error":"no data"}));
        assert!(validate_dump(&report, "current").unwrap_err().to_string().contains("no data"));
        *report["files"].as_array_mut().unwrap().last_mut().unwrap() = valid;
        manager.rebuild_from_dump_dir(&dir, &report, "current").unwrap();
        let cached = MasterManager::new(manager.pack_path()).contest_master("current").unwrap();
        assert!(cached.has_table(AUTO_RESOURCES) && cached.table(AUTO_RESOURCES).is_empty());
        fs::remove_file(dir.path().join(format!("{AUTO_RESOURCES}.json"))).unwrap();
        let err = manager.rebuild_from_dump_dir(&dir, &report, "current").unwrap_err();
        assert!(err.to_string().contains(AUTO_RESOURCES));
        assert!(manager.contest_master("current").unwrap().has_table(AUTO_RESOURCES));
        drop(dir);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_sync_cannot_relabel_a_previous_dump_or_discard_the_loaded_pack() {
        let root = std::env::temp_dir().join(format!("pilot-sync-{}", Uuid::new_v4()));
        let manager = MasterManager::new(root.join("rules.gkmp"));
        let (first, report) = export(&root, "one");
        manager.rebuild_from_dump_dir(&first, &report, "one").unwrap();
        let pinned = manager.contest_master("one").unwrap();
        let (next, mut report) = export(&root, "two");
        assert!(manager.rebuild_from_dump_dir(&next, &report, "one").is_err());

        let entries = report["files"].as_array_mut().unwrap();
        let i = entries.iter().position(|e| e["table"] == "ProduceExamAutoEvaluation").unwrap();
        let ok = entries.remove(i);
        // Even a parseable file left on disk is not proof of RPC success.
        assert!(manager.rebuild_from_dump_dir(&next, &report, "two").is_err());
        report["files"].as_array_mut().unwrap().push(json!({
            "table":"ProduceExamAutoEvaluation","error":"failed"
        }));
        assert!(manager.rebuild_from_dump_dir(&next, &report, "two").is_err());
        *report["files"].as_array_mut().unwrap().last_mut().unwrap() = ok;
        fs::remove_file(next.path().join("ProduceExamAutoGrowEffectEvaluation.json")).unwrap();
        assert!(manager.rebuild_from_dump_dir(&next, &report, "two").is_err());
        assert!(manager.contest_master("two").is_err());
        assert!(Arc::ptr_eq(&pinned, &manager.contest_master("one").unwrap()));
        assert_eq!(MasterManager::new(manager.pack_path()).load_cached().unwrap().master_hash.as_deref(), Some("one"));

        let (fresh, report) = export(&root, "two");
        manager.rebuild_from_dump_dir(&fresh, &report, "two").unwrap();
        assert_eq!(pinned.master_version(), Some("one"));
        assert!(manager.contest_master("one").is_err());
        assert_eq!(manager.contest_master("two").unwrap().master_version(), Some("two"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cached_sidecar_cannot_override_checksum_or_embedded_version() {
        let root = std::env::temp_dir().join(format!("pilot-metadata-{}", Uuid::new_v4()));
        let manager = MasterManager::new(root.join("rules.gkmp"));
        let (dir, report) = export(&root, "source");
        let mut meta = manager.rebuild_from_dump_dir(&dir, &report, "source").unwrap();
        meta.master_hash = Some("wrong".into());
        fs::write(&manager.meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        let other = MasterManager::new(manager.pack_path());
        assert!(other.contest_master("wrong").is_err());
        meta.master_hash = Some("source".into());
        meta.gkmp_sha256 = Some("wrong".into());
        fs::write(&manager.meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
        assert!(other.contest_master("source").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_pack_still_serves_production_until_an_explicit_upgrade() {
        let root = std::env::temp_dir().join(format!("pilot-legacy-{}", Uuid::new_v4()));
        let dir = MasterDump::new(&root).unwrap();
        for table in master_pack::REQUIRED_TABLES {
            fs::write(dir.path().join(format!("{table}.json")), b"[]").unwrap();
        }
        let manager = MasterManager::new(root.join("rules.gkmp"));
        let header = master_pack::build_pack_file(dir.path(), manager.pack_path(), 1).unwrap();
        fs::write(&manager.meta_path, json!({
            "masterHash":"legacy", "dumpVersion":2, "gkmpSha256":header.sha256_hex()
        }).to_string()).unwrap();
        manager.load_cached().unwrap();
        assert!(manager.master().is_ok());
        assert!(manager.needs_rebuild("legacy"));
        assert!(manager.contest_master("legacy").is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
