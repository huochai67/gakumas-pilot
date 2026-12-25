//! Contest formation optimization request contracts, live option validation,
//! capture envelope unpacking, and rival lineup validation.

use engine_contest::model::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{PilotError, PilotResult};

use super::physics::find_team;
use super::POSITIONS;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PairStrategy {
    pub main_memory_id: String,
    #[serde(default)]
    pub sub_memory_id: Option<String>,
    pub exam_effect_type: String,
    #[serde(default)]
    pub power: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OptimizeRequest {
    pub snapshot: PvpSnapshot,
    #[serde(default = "default_objective")]
    pub objective: String,
    #[serde(default)]
    pub rival: Option<String>,
    #[serde(default = "default_seed")]
    pub seed: u32,
    #[serde(default = "default_samples")]
    pub samples: usize,
    #[serde(default = "default_threads")]
    pub threads: usize,
    #[serde(default = "default_budget_ms")]
    pub budget_ms: u64,
    #[serde(default = "default_pair_limit")]
    pub pair_limit: usize,
    #[serde(default)]
    pub pair_strategies: Vec<PairStrategy>,
    #[serde(default)]
    pub allow_inferred_strategy: bool,
}

fn default_objective() -> String {
    "season_score".into()
}
fn default_seed() -> u32 {
    1
}
fn default_samples() -> usize {
    64
}
fn default_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(12))
}
fn default_budget_ms() -> u64 {
    120_000
}
fn default_pair_limit() -> usize {
    256
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Objective {
    SeasonScore,
    RivalWinRate,
}

/// Validate live optimization options *before* reading full memory inventory or calling
/// `pvp_resolve_pairs` over the game bridge. Returns the validated `objective` string.
pub(crate) fn validate_live_options(options: &Value) -> PilotResult<String> {
    let map = match options {
        Value::Object(map) => map,
        Value::Null => return Ok(default_objective()),
        _ => {
            return Err(PilotError::Solver(
                "optimize options must be a JSON object".into(),
            ))
        }
    };
    let objective = match map.get("objective") {
        None | Some(Value::Null) => default_objective(),
        Some(Value::String(s)) if matches!(s.as_str(), "season_score" | "rival_win_rate") => {
            s.clone()
        }
        Some(other) => {
            return Err(PilotError::Solver(format!(
                "unknown optimize objective: {other}"
            )))
        }
    };
    if let Some(rival) = map.get("rival").filter(|v| !v.is_null()) {
        if !rival
            .as_str()
            .is_some_and(|s| matches!(s, "high" | "middle" | "low"))
        {
            return Err(PilotError::Solver(
                "rival must be high, middle or low".into(),
            ));
        }
    }
    let check_u64 = |key: &str, lo: u64, hi: u64| -> PilotResult<()> {
        if let Some(v) = map.get(key).filter(|v| !v.is_null()) {
            let Some(n) = v.as_u64() else {
                return Err(PilotError::Solver(format!("{key} must be {lo}..={hi}")));
            };
            if !(lo..=hi).contains(&n) {
                return Err(PilotError::Solver(format!("{key} must be {lo}..={hi}")));
            }
        }
        Ok(())
    };
    check_u64("samples", 1, 4096)?;
    check_u64("threads", 1, 64)?;
    check_u64("budgetMs", 1, 600_000)?;
    check_u64("pairLimit", 4, 1024)?;
    check_u64("seed", 0, u64::from(u32::MAX))?;
    if let Some(v) = map.get("allowInferredStrategy").filter(|v| !v.is_null()) {
        if !v.is_boolean() {
            return Err(PilotError::Solver(
                "allowInferredStrategy must be a boolean".into(),
            ));
        }
    }
    if let Some(v) = map.get("pairStrategies").filter(|v| !v.is_null()) {
        if !v.is_array() {
            return Err(PilotError::Solver("pairStrategies must be an array".into()));
        }
    }
    Ok(objective)
}

/// Normalize raw `pvp_state` JSON, CLI `call`, or CLI `eval` envelopes.
pub(super) fn unpack_request(mut raw: Value) -> PilotResult<OptimizeRequest> {
    let fields = raw.as_object_mut().ok_or_else(|| {
        PilotError::Solver("expected a contest optimization request object".into())
    })?;
    fields.remove("mode");
    let snap = fields
        .get_mut("snapshot")
        .ok_or_else(|| PilotError::Solver("missing contest snapshot".into()))?;
    engine_contest::unpack_capture(snap).map_err(PilotError::Solver)?;
    serde_json::from_value(raw)
        .map_err(|e| PilotError::Solver(format!("invalid contest optimize request: {e}")))
}

pub(super) fn request_master_hash(raw: &Value) -> PilotResult<String> {
    let mut snap = raw["snapshot"].clone();
    engine_contest::unpack_capture(&mut snap).map_err(PilotError::Solver)?;
    let hash = snap["rules"]["masterHash"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| PilotError::Master("missing snapshot.rules.masterHash".into()))?;
    Ok(hash.to_owned())
}

#[derive(Clone, Copy)]
struct RivalSelection<'a> {
    main: &'a PvpMemory,
    sub: Option<&'a PvpMemory>,
}

impl RivalSelection<'_> {
    fn valid_for(self, stage: &PvpStage) -> bool {
        let main = self.main;
        !main.idol_card_id.is_empty()
            && !main.character_id.is_empty()
            && matches!(main.plan_type.as_str(), "Plan1" | "Plan2" | "Plan3")
            && (stage.plan_type == "Common" || stage.plan_type == main.plan_type)
            && self.sub.is_none_or(|sub| {
                !sub.idol_card_id.is_empty()
                    && sub.character_id == main.character_id
                    && sub.plan_type == main.plan_type
                    && (main.memory_id.is_empty() || main.memory_id != sub.memory_id)
            })
    }

    fn conflicts(self, other: Self, same_stage: bool) -> bool {
        let reused = |m: &PvpMemory| {
            !m.memory_id.is_empty()
                && (m.memory_id == other.main.memory_id
                    || other.sub.is_some_and(|s| m.memory_id == s.memory_id))
        };
        self.main.idol_card_id == other.main.idol_card_id
            || (same_stage && self.main.character_id == other.main.character_id)
            || reused(self.main)
            || self.sub.is_some_and(reused)
    }
}

pub(super) fn validate_rival_teams(stages: &[&PvpStage], teams: &[PvpTeam]) -> bool {
    if stages.is_empty() || stages.len() > 3 || teams.len() != stages.len() {
        return false;
    }
    let mut occupied: [[Option<RivalSelection>; POSITIONS]; 3] = [[None; POSITIONS]; 3];
    for (i, stage) in stages.iter().enumerate() {
        let Ok(team) = find_team(teams, stage.stage) else {
            return false;
        };
        if team.slots.iter().all(Option::is_none) {
            return false;
        }
        for (pos, slot) in team.slots.iter().enumerate() {
            let Some(slot) = slot else { continue };
            if pos >= POSITIONS || slot.conversions.is_none() {
                return false;
            }
            let selection = RivalSelection {
                main: &slot.main,
                sub: slot.sub.as_ref(),
            };
            if !selection.valid_for(stage)
                || occupied[..=i].iter().enumerate().any(|(k, row)| {
                    row.iter()
                        .flatten()
                        .any(|&other| selection.conflicts(other, i == k))
                })
            {
                return false;
            }
            occupied[i][pos] = Some(selection);
        }
    }
    true
}
