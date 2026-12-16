use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::Utc;
use pilot_protocol::{BridgeEvent, GameSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::PilotResult;

mod capture;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepRecord {
    pub seq: u64,
    pub ts_ms: i64,
    pub run_id: String,
    pub source: String,
    pub method: String,
    pub params: Value,
    pub ok: bool,
    pub elapsed_ms: u64,
    pub screen: Option<String>,
    pub top_layer: Option<String>,
    pub error_code: Option<String>,
    pub summary: String,
}

/// Passive side-channel recorder:
/// - Writes lightweight `steps.jsonl` with zero screenshot overhead.
/// - On error / stall, dumps the recent snapshot & event ring buffer + optional screenshot path.
/// - Exports a single self-contained troubleshooting JSON bundle by `run_id`.
pub struct TraceRecorder {
    runs_dir: PathBuf,
    inner: Mutex<TraceInner>,
}

struct TraceInner {
    run_id: String,
    seq: u64,
    run_dir: PathBuf,
    capture: capture::Capture,
}

impl TraceRecorder {
    pub fn new(runs_dir: impl Into<PathBuf>) -> PilotResult<Self> {
        let runs_dir = runs_dir.into();
        let run_id = format!(
            "{}_{}",
            Utc::now().format("%Y%m%d_%H%M%S"),
            &Uuid::new_v4().to_string()[..8]
        );
        let run_dir = runs_dir.join(&run_id);
        Ok(Self {
            runs_dir,
            inner: Mutex::new(TraceInner {
                run_id,
                seq: 0,
                run_dir,
                capture: capture::Capture::default(),
            }),
        })
    }

    pub fn current_run_id(&self) -> String {
        self.inner.lock().unwrap().run_id.clone()
    }

    pub fn start_new_run(&self, label: &str) -> PilotResult<String> {
        let safe_label: String = label
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .take(32)
            .collect();
        let run_id = format!(
            "{}_{}_{}",
            Utc::now().format("%Y%m%d_%H%M%S"),
            safe_label,
            &Uuid::new_v4().to_string()[..6]
        );
        let run_dir = self.runs_dir.join(&run_id);
        let mut g = self.inner.lock().unwrap();
        g.run_id = run_id.clone();
        g.seq = 0;
        g.run_dir = run_dir;
        g.capture = capture::Capture::default();
        Ok(run_id)
    }

    pub fn record_step(
        &self,
        source: &str,
        method: &str,
        params: Value,
        ok: bool,
        elapsed_ms: u64,
        state: &GameSnapshot,
        error_code: Option<String>,
        summary: String,
    ) -> PilotResult<StepRecord> {
        self.record_call(source, method, params, ok, elapsed_ms, state, error_code, summary, None)
    }

    pub(crate) fn record_call(
        &self, source: &str, method: &str, params: Value, ok: bool, elapsed_ms: u64,
        state: &GameSnapshot, error_code: Option<String>, summary: String, reply: Option<&Value>,
    ) -> PilotResult<StepRecord> {
        let mut g = self.inner.lock().unwrap();
        g.seq += 1;
        let rec = StepRecord {
            seq: g.seq,
            ts_ms: Utc::now().timestamp_millis(),
            run_id: g.run_id.clone(),
            source: source.to_string(),
            method: method.to_string(),
            params,
            ok,
            elapsed_ms,
            screen: state.screen.clone(),
            top_layer: state.top_layer.clone(),
            error_code,
            summary,
        };
        fs::create_dir_all(&g.run_dir)?;
        let path = g.run_dir.join("steps.jsonl");
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(f, "{}", serde_json::to_string(&rec)?)?;
        if let Err(e) = g.capture_step(&rec, reply) {
            tracing::warn!("capture {method}: {e}");
        }
        Ok(rec)
    }

    /// Persist a ring-buffer incident snapshot on error/stall/handoff.
    pub fn record_incident(
        &self,
        reason: &str,
        recent_snapshots: &[GameSnapshot],
        recent_events: &[BridgeEvent],
        screenshot_path: Option<&str>,
    ) -> PilotResult<PathBuf> {
        let g = self.inner.lock().unwrap();
        fs::create_dir_all(&g.run_dir)?;
        let file = g
            .run_dir
            .join(format!("incident_{}.json", Utc::now().timestamp_millis()));
        let payload = json!({
            "runId": g.run_id,
            "tsMs": Utc::now().timestamp_millis(),
            "reason": reason,
            "screenshotPath": screenshot_path,
            "recentSnapshots": recent_snapshots,
            "recentEvents": recent_events,
        });
        fs::write(&file, serde_json::to_vec_pretty(&payload)?)?;
        Ok(file)
    }

    /// Export a self-contained JSON bundle for humans or external AI Agents via CLI.
    pub fn export_bundle(&self, run_id: Option<&str>, out_path: Option<&Path>) -> PilotResult<PathBuf> {
        let target_id = match run_id {
            Some(id) if !id.is_empty() => id.to_string(),
            _ => self.current_run_id(),
        };
        let run_dir = self.runs_dir.join(&target_id);
        let steps_path = run_dir.join("steps.jsonl");
        let mut steps = Vec::new();
        if steps_path.exists() {
            let text = fs::read_to_string(&steps_path)?;
            for line in text.lines() {
                if let Ok(v) = serde_json::from_str::<Value>(line) {
                    steps.push(v);
                }
            }
        }
        let mut incidents = Vec::new();
        if run_dir.exists() {
            for entry in fs::read_dir(&run_dir)? {
                let p = entry?.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with("incident_") && name.ends_with(".json") {
                        if let Ok(text) = fs::read_to_string(&p) {
                            if let Ok(v) = serde_json::from_str::<Value>(&text) {
                                incidents.push(v);
                            }
                        }
                    }
                }
            }
        }

        let dst = match out_path {
            Some(p) => p.to_path_buf(),
            None => self.runs_dir.join(format!("bundle_{target_id}.json")),
        };
        if let Some(parent) = dst.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let bundle = json!({
            "bundleVersion": 2,
            "exportedAt": Utc::now().to_rfc3339(),
            "runId": target_id,
            "stepCount": steps.len(),
            "steps": steps,
            "incidents": incidents,
            "capture": capture::export(&run_dir)?,
        });
        fs::write(&dst, serde_json::to_vec_pretty(&bundle)?)?;
        Ok(dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lazy_run_dir_is_not_created_until_first_event() {
        let tmp = std::env::temp_dir().join(format!("pilot_trace_lazy_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        let rec = TraceRecorder::new(&tmp).unwrap();
        let id1 = rec.current_run_id();
        assert!(!tmp.join(&id1).exists(), "new() must not eagerly create run dir");

        let id2 = rec.start_new_run("daily").unwrap();
        assert!(!tmp.join(&id2).exists(), "start_new_run() must not eagerly create run dir");

        rec.record_step(
            "test",
            "state",
            json!({}),
            true,
            1,
            &GameSnapshot::default(),
            None,
            "ok".into(),
        )
        .unwrap();
        assert!(tmp.join(&id2).join("steps.jsonl").exists());
        assert!(!tmp.join(&id1).exists());

        let _ = fs::remove_dir_all(&tmp);
    }
}
