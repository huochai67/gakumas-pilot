use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use engine_bench::BenchMasterIndex;
use engine_core::master_pack;
use engine_core::Master;
use serde::{Deserialize, Serialize};
use tracing::info;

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

// Version 2 adds final difficulty metadata and HIF composite item recipes.
const DUMP_VERSION: u32 = 2;

struct LoadedMaster {
    master: Arc<Master>,
    bench_index: Arc<BenchMasterIndex>,
    meta: MasterMeta,
}

/// Manages `.gkmp` MasterPack loading, caching, and automatic rebuild from bridge `master_dump`.
pub struct MasterManager {
    pack_path: PathBuf,
    meta_path: PathBuf,
    loaded: RwLock<Option<LoadedMaster>>,
}

impl MasterManager {
    pub fn new(pack_path: impl Into<PathBuf>) -> Self {
        let pack_path = pack_path.into();
        let meta_path = pack_path.with_extension("gkmp.meta.json");
        Self {
            pack_path,
            meta_path,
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

    pub fn needs_rebuild(&self, live_master_hash: &str) -> bool {
        if live_master_hash.is_empty() {
            return false;
        }
        if !self.pack_path.exists() {
            return true;
        }
        let meta = self.meta();
        meta.dump_version != DUMP_VERSION || meta.master_hash.as_deref() != Some(live_master_hash)
    }

    /// Cold-load cached `.gkmp` from disk (~50ms).
    pub fn load_cached(&self) -> PilotResult<MasterMeta> {
        if !self.pack_path.exists() {
            return Err(PilotError::Master(format!(
                "cached master pack not found at {}",
                self.pack_path.display()
            )));
        }
        let bytes = fs::read(&self.pack_path)?;
        let header = master_pack::inspect_header(&bytes).map_err(PilotError::Master)?;
        let master = Arc::new(Master::from_bytes(&bytes).map_err(PilotError::Master)?);
        let bench_index = Arc::new(BenchMasterIndex::build(Arc::clone(&master)));

        let mut meta = self.read_meta_file().unwrap_or_default();
        meta.gkmp_sha256 = Some(header.sha256_hex());
        meta.pack_path = Some(self.pack_path.display().to_string());

        *self.loaded.write().unwrap() = Some(LoadedMaster {
            master,
            bench_index,
            meta: meta.clone(),
        });
        info!(
            path = %self.pack_path.display(),
            sha256 = %header.sha256_hex(),
            "loaded cached .gkmp master pack"
        );
        Ok(meta)
    }

    /// Compile a fresh `.gkmp` directly from a `master_dump` JSON (or YAML) directory
    /// and hot-swap it into memory.
    pub fn rebuild_from_dump_dir(
        &self,
        dump_dir: &Path,
        master_hash: Option<String>,
    ) -> PilotResult<MasterMeta> {
        let header = master_pack::build_pack_file(dump_dir, &self.pack_path, 3)
            .map_err(PilotError::Master)?;
        let meta = MasterMeta {
            master_hash,
            dump_version: DUMP_VERSION,
            gkmp_sha256: Some(header.sha256_hex()),
            pack_path: Some(self.pack_path.display().to_string()),
        };
        if let Some(parent) = self.meta_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(&self.meta_path, serde_json::to_vec_pretty(&meta)?)?;
        self.load_cached()
    }

    fn read_meta_file(&self) -> Option<MasterMeta> {
        let bytes = fs::read(&self.meta_path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }
}
