//! Analysis streams share the task trace lock. All inputs are observations; no bridge calls.
use super::*;
use crate::{master::MasterMeta, ExamSolveResult, LiveExamStepOptions};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Capture {
    manifest: Value,
    active: bool,
    step: Option<u64>,
    schedule_id: Option<String>,
    offer_id: Option<String>,
    handoff: Option<String>,
    exam: Option<Exam>,
    serial: u64,
}

#[derive(Default)]
struct Exam {
    key: Option<String>,
    number: u64,
    phase: String,
    file: String,
    count: u64,
    history: VecDeque<Value>,
    plan: Option<Value>,
    last_score: Option<(f64, u64)>,
}

fn write_row(path: &Path, row: &Value) -> PilotResult<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(row)?)?;
    Ok(())
}

fn versions(master: &MasterMeta) -> Value {
    json!({
        "pilotVersion": env!("CARGO_PKG_VERSION"), "pilotRevision": env!("PILOT_REV"),
        "solverVersion": env!("PILOT_ENGINE_REV"), "masterHash":master.master_hash,
        "gkmpSha256":master.gkmp_sha256,
    })
}

impl TraceRecorder {
    pub fn record_produce_event(&self, mut row: Value, master: &MasterMeta) -> PilotResult<()> {
        if !row["kind"].is_string() {
            return Err(crate::PilotError::Other(
                "missing produce event kind".into(),
            ));
        }
        let mut g = self.inner.lock().unwrap();
        match row["kind"].as_str() {
            Some("produce_start") => {
                let id = row["produceRunId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&g.run_id)
                    .to_owned();
                let mut manifest = versions(master);
                manifest["schemaVersion"] = json!(1);
                manifest["runId"] = json!(g.run_id);
                manifest["produceRunId"] = json!(id);
                manifest["startedAt"] = json!(Utc::now().to_rfc3339());
                manifest["config"] = row["config"].take();
                manifest["mode"] = row["mode"].clone();
                manifest["status"] = json!("running");
                g.capture = Capture {
                    manifest,
                    active: true,
                    ..Default::default()
                };
                g.save_manifest()?;
            }
            _ if !g.capture.active => return Ok(()),
            Some("produce_end") => {
                if row["status"] == "interrupted" {
                    if let Some(reason) = g.capture.handoff.take() {
                        row["reason"] = json!(reason);
                    }
                }
                g.capture.active = false;
                g.capture.exam = None;
                g.capture.manifest["endedAt"] = json!(Utc::now().to_rfc3339());
                g.capture.manifest["status"] = row["status"].clone();
                g.capture.manifest["reason"] = row["reason"].clone();
                g.save_manifest()?;
            }
            Some("handoff") => g.capture.handoff = row["reason"].as_str().map(str::to_owned),
            Some("resume") => g.capture.handoff = None,
            Some("day_start") => {
                g.capture.schedule_id = row["decisionId"].as_str().map(str::to_owned);
                g.capture.offer_id = None;
            }
            Some("offer" | "reward_offer") => {
                g.capture.offer_id = row["decisionId"].as_str().map(str::to_owned);
            }
            Some("action_not_sent") if g.capture.exam.is_some() => {
                g.stamp(&mut row);
                row["mismatch"] = json!(g.slice("action_not_sent", &row)?);
                return g.exam_row(&row);
            }
            _ => {}
        }
        g.produce_row(row)
    }

    pub(crate) fn reset_exam_capture(&self) {
        let mut g = self.inner.lock().unwrap();
        if !g.capture.active {
            g.capture.exam = None;
            return;
        }
        if let Some(ex) = &mut g.capture.exam {
            ex.history.clear();
            ex.plan = None;
            ex.last_score = None;
        }
    }

    pub(crate) fn capture_solver(
        &self,
        state: &Value,
        opts: &LiveExamStepOptions,
        result: &ExamSolveResult,
        master: &MasterMeta,
    ) -> PilotResult<Value> {
        let mut g = self.inner.lock().unwrap();
        if g.capture.manifest.is_null() || g.capture.manifest["masterHash"].is_null() {
            let v = versions(master);
            if g.capture.manifest.is_null() {
                g.capture.manifest = v;
                g.capture.manifest["schemaVersion"] = json!(1);
                g.capture.manifest["runId"] = json!(g.run_id);
                g.capture.manifest["produceRunId"] = json!(g.run_id);
                g.capture.manifest["mode"] = json!("solver");
                g.save_manifest()?;
            } else if master.master_hash.is_some() {
                g.capture
                    .manifest
                    .as_object_mut()
                    .unwrap()
                    .extend(v.as_object().unwrap().clone());
                g.save_manifest()?;
            }
        }
        let key = crate::solver::make_session_key(state);
        if g.capture.exam.is_none()
            || g.capture.exam.as_ref().is_some_and(|ex| {
                ex.phase == "standalone" && ex.key.as_ref().is_some_and(|previous| previous != &key)
            })
        {
            g.start_exam(&json!({"phase":"standalone"}))?;
        }
        let ex = g.capture.exam.as_mut().unwrap();
        ex.key = Some(key);
        ex.count += 1;
        let mut row = json!({
            "kind":"solver_step", "liveState": state, "options":opts, "decision":result,
            "turn":state["currentTurn"], "versions":versions(master),
        });
        let differences = compare(state, &result.raw);
        row["differences"] = json!(differences);
        g.stamp(&mut row);
        let mut link = json!({
            "examNumber":row["examNumber"],"actionNumber":row["actionNumber"],
            "decisionId":row["decisionId"],"produceRunId":row["produceRunId"], "stepNumber":row["stepNumber"],
            "driftReason":result.raw["driftReason"], "fallbackReason":result.raw["fallbackReason"],
            "priorExpected":result.raw["priorExpected"],
        });
        if let Some(kind) = differences.first().and_then(|d| d["kind"].as_str()) {
            let path = g.slice(kind, &row)?;
            row["mismatch"] = json!(path);
            link["mismatch"] = json!(path);
            link["mismatchKind"] = json!(kind);
        }
        g.exam_row(&row)?;
        // The stream is append-only. Only historical rows in a later slice
        // embed replies that arrived after the recommendation was written.
        row["actions"] = json!([]);
        let ex = g.capture.exam.as_mut().unwrap();
        if result.raw["actions"].is_array() {
            ex.plan = Some(row.clone());
        }
        // A fallback may have no estimate. Retain the last actual forecast and
        // its action number so the final comparison never shifts to a later move.
        if let Some(score) = result.expected_score.filter(|v| v.is_finite()) {
            ex.last_score = Some((score, ex.count));
        }
        if ex.history.len() == 4 {
            ex.history.pop_front();
        }
        ex.history.push_back(row);
        Ok(link)
    }
}

impl TraceInner {
    fn save_manifest(&self) -> PilotResult<()> {
        fs::create_dir_all(&self.run_dir)?;
        let path = self.run_dir.join("manifest.json");
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&self.capture.manifest)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    fn stamp(&self, row: &mut Value) {
        row["schemaVersion"] = json!(1);
        row["tsMs"] = json!(Utc::now().timestamp_millis());
        row["runId"] = json!(self.run_id);
        row["produceRunId"] = self.capture.manifest["produceRunId"].clone();
        if row["stepNumber"].is_null() {
            row["stepNumber"] = json!(self.capture.step);
        }
        if let Some(ex) = self.capture.exam.as_ref().filter(|_| {
            matches!(
                row["kind"].as_str(),
                Some(
                    "produce_exam_start"
                        | "produce_exam_result"
                        | "solver_step"
                        | "exam_action"
                        | "action_not_sent"
                        | "handoff"
                        | "resume"
                )
            ) || row["differences"].is_array()
                || row["current"].is_object()
        }) {
            row["examNumber"] = json!(ex.number);
            row["phase"] = json!(ex.phase);
            row["actionNumber"] = json!(ex.count);
            if ex.count > 0 && row["decisionId"].is_null() {
                row["decisionId"] =
                    json!(format!("{}:exam:{}:{}", self.run_id, ex.number, ex.count));
            }
        }
    }

    fn produce_row(&mut self, mut row: Value) -> PilotResult<()> {
        if let Some(step) = row["stepNumber"]
            .as_u64()
            .or_else(|| row["state"]["stepNumber"].as_u64())
        {
            self.capture.step = Some(step);
        }
        self.stamp(&mut row);
        write_row(&self.run_dir.join("produce.jsonl"), &row)
    }

    fn start_exam(&mut self, p: &Value) -> PilotResult<()> {
        self.capture.serial += 1;
        let number = p["examNumber"].as_u64().unwrap_or(self.capture.serial);
        let phase = match p["phase"].as_str() {
            Some(s @ ("lesson" | "midterm" | "final")) => s,
            _ => "standalone",
        };
        self.capture.exam = Some(Exam {
            number,
            phase: phase.to_string(),
            file: format!("exams/{number:02}_{phase}.jsonl"),
            ..Default::default()
        });
        fs::create_dir_all(self.run_dir.join("exams"))?;
        Ok(())
    }

    fn exam_row(&self, row: &Value) -> PilotResult<()> {
        if let Some(ex) = &self.capture.exam {
            write_row(&self.run_dir.join(&ex.file), row)?;
        }
        Ok(())
    }

    fn slice(&self, kind: &str, current: &Value) -> PilotResult<String> {
        let ex = self.capture.exam.as_ref().unwrap();
        let path = format!(
            "mismatches/{:02}_turn{:02}_action{:03}_{}_{}.json",
            ex.number,
            current["turn"].as_i64().unwrap_or(0),
            ex.count,
            kind,
            self.seq
        );
        let mut slice = json!({
            "kind":kind,"turn":current["turn"],"manifest":self.capture.manifest,
            "planOrigin":ex.plan,"history":ex.history,"current":current,
            "expected":current["decision"]["raw"]["priorExpected"],
            "differences":current["differences"],
        });
        self.stamp(&mut slice);
        fs::create_dir_all(self.run_dir.join("mismatches"))?;
        fs::write(self.run_dir.join(&path), serde_json::to_vec(&slice)?)?;
        Ok(path)
    }

    pub(super) fn capture_step(
        &mut self,
        rec: &StepRecord,
        reply: Option<&Value>,
    ) -> PilotResult<()> {
        let method = rec.method.as_str();
        if self.capture.active
            && matches!(
                method,
                "produce_deck_change"
                    | "produce_deck_decision"
                    | "produce_exam_start"
                    | "produce_exam_result"
                    | "produce_evaluation"
                    | "script_error"
            )
        {
            let p = &rec.params;
            if method == "produce_exam_start" {
                self.start_exam(p)?;
            }
            let mut row = json!({"kind":method,"seq":rec.seq,"data":p,
                "stepNumber":p.get("stepNumber").unwrap_or(&p["state"]["stepNumber"]),
                "decisionId":p.get("decisionId").unwrap_or(&p["relatedAction"]["decisionId"])});
            if method == "script_error" {
                row["error"] = json!(rec.summary);
            }
            if matches!(method, "produce_exam_start" | "produce_exam_result") {
                if let Some(n) = p["stepNumber"].as_u64() {
                    self.capture.step = Some(n);
                }
                self.stamp(&mut row);
                if method == "produce_exam_result" {
                    if let Some(ex) = &self.capture.exam {
                        if let (Some((expected, action)), Some(actual)) =
                            (ex.last_score, p["score"].as_f64())
                        {
                            row["forecastActionNumber"] = json!(action);
                            row["expectedScore"] = json!(expected);
                            if expected != actual && p["source"] != "unconfirmed" {
                                row["turn"] = json!(ex.history.back().map(|r| &r["turn"]));
                                row["differences"] = json!([{"kind":"final_score_drift","expected":expected,"actual":actual}]);
                                row["mismatch"] = json!(self.slice("final_score_drift", &row)?);
                            }
                        }
                    }
                }
                self.exam_row(&row)?;
            }
            self.produce_row(row)?;
            if method == "produce_deck_decision" {
                self.capture.offer_id = None;
            }
            if method == "produce_exam_result" {
                self.capture.exam = None;
            }
            return Ok(());
        }
        if self.capture.exam.is_some()
            && (matches!(
                method,
                "exam_play" | "exam_drink" | "exam_end_turn" | "exam_select_cards"
            ) || (method == "tower_action"
                && matches!(rec.params["phase"].as_str(), Some("exam" | "turn_confirm" | "retire_confirm")))
                || (method == "sheet_confirm"
                && ["DrinkConfirm", "TurnEnd", "SkipConfirm"].iter().any(|s| {
                    rec.params["expectedLayer"]
                        .as_str()
                        .is_some_and(|l| l.contains(s))
                }))
                || (method == "click_path"
                    && rec.params["path"]
                        .as_str()
                        .is_some_and(|s| s.ends_with("/SkipButton"))))
        {
            let mut row = json!({"kind":"exam_action","seq":rec.seq,"method":method,"params":rec.params,
                "reply":reply,"ok":rec.ok,"errorCode":rec.error_code,"summary":rec.summary});
            self.stamp(&mut row);
            if let Some(decision) = self
                .capture
                .exam
                .as_mut()
                .and_then(|e| e.history.back_mut())
            {
                row["turn"] = decision["turn"].clone();
                decision["actions"]
                    .as_array_mut()
                    .unwrap()
                    .push(row.clone());
                let message = row["reply"]["message"].as_str().unwrap_or("");
                let rejected = [
                    "EXAM_NOT_ACTIVE",
                    "BUSY:",
                    "NO_PLAYABLE_CARD",
                    "bad hand index",
                    "bad drink index",
                    "no ExamFooterPresenter",
                    "TURN_END_NOT_AVAILABLE:",
                    "NO_CARD_SELECTOR_ACTIVE",
                    "card select NOT confirmed",
                    "card select failed:",
                    "exam_play failed:",
                    "exam_drink failed:",
                    "exam_end_turn failed:",
                    "exam_select_cards failed:",
                ]
                .iter()
                .any(|s| message.starts_with(s));
                if !rec.ok || rejected {
                    let kind = match rec.error_code.as_deref() {
                        Some("BRIDGE_DISCONNECTED" | "EXECUTION_UNKNOWN" | "BRIDGE_ERROR") => {
                            "action_uncertain"
                        }
                        _ => "action_rejected",
                    };
                    row["mismatch"] = json!(self.slice(kind, &row)?);
                }
            }
            self.exam_row(&row)?;
        } else if self.capture.active
            && matches!(
                method,
                "produce_step_choose"
                    | "produce_event_choose"
                    | "produce_customize_choose"
                    | "produce_drink_max_discard"
                    | "produce_outing_choose"
                    | "produce_reward_action"
                    | "produce_shop_buy"
                    | "produce_select_scenario"
                    | "produce_select_idol"
                    | "produce_formation"
                    | "produce_live_action"
                    | "exam_select_cards"
            )
        {
            let id = match method {
                "produce_step_choose" => &self.capture.schedule_id,
                "produce_reward_action" | "produce_shop_buy" => &self.capture.offer_id,
                _ => &None,
            };
            self.produce_row(json!({"kind":"produce_action","seq":rec.seq,"method":method,"decisionId":id,
                "params":rec.params,"reply":reply,"ok":rec.ok,"errorCode":rec.error_code,"summary":rec.summary}))?;
        }
        Ok(())
    }
}

fn compare(live: &Value, raw: &Value) -> Vec<Value> {
    let mut differences = vec![];
    if let Some(reason) = raw["fallbackReason"].as_str() {
        let kind = if reason.starts_with("selection_mismatch") {
            "selection_mismatch"
        } else if reason.starts_with("action_rejected") {
            "action_rejected"
        } else {
            "solver_fallback"
        };
        differences.push(json!({"kind":kind,"reason":reason}));
        return differences;
    }
    let reason = raw["driftReason"].as_str().unwrap_or("");
    // End-turn bridge and modal selections do not consume the next queued move.
    if matches!(
        reason,
        "objective changed" | "search budget increased" | "drink availability changed"
    ) || matches!(
        raw["mode"].as_str(),
        Some("plan-cache-end-turn" | "plan-cache-final-end" | "plan-select")
    ) {
        return differences;
    }
    let expected = &raw["priorExpected"];
    for (field, kind) in [
        ("currentTurn", "turn_mismatch"),
        ("score", "score_drift"),
        ("stamina", "stamina_drift"),
        ("remainingPlays", "plays_drift"),
        ("block", "status_drift"),
        ("statusValues/fullPowerPoint", "status_drift"),
        ("randomState", "rng_drift"),
        ("statusValues/lessonBuff", "status_drift"),
        ("statusValues/parameterBuffTurn", "status_drift"),
        ("statusValues/lessonParameterMultiple", "status_drift"),
    ] {
        let key = format!("/{field}");
        let actual = if field == "remainingPlays" {
            if !live["isTurnCardPlayEnd"].is_boolean() || !live["playableValueAddCount"].is_number()
            {
                continue;
            }
            raw.get("liveRemainingPlays")
        } else {
            live.pointer(&key)
        };
        if let (Some(a), Some(e)) = (
            actual.and_then(Value::as_f64),
            expected.pointer(&key).and_then(Value::as_f64),
        ) {
            if (a - e).abs() > 1e-5 && !(field == "randomState" && a == 0.0) {
                differences.push(json!({"kind":kind,"field":field,"expected":e,"actual":a}));
            }
        }
    }
    if let (Some(a), Some(e)) = (live["stanceType"].as_str(), expected["stanceType"].as_str()) {
        if !a.is_empty() && a != "Unknown" {
            if a != e {
                differences.push(
                    json!({"kind":"status_drift","field":"stanceType","expected":e,"actual":a}),
                );
            } else if let (Some(a), Some(e)) =
                (live["stanceStep"].as_i64(), expected["stanceStep"].as_i64())
            {
                if a > 0 && a != e {
                    differences.push(
                        json!({"kind":"status_drift","field":"stanceStep","expected":e,"actual":a}),
                    );
                }
            }
        }
    }
    if let Some(hand) = raw.get("handDrift").filter(|h| h.is_object()) {
        let mut growth = false;
        if let (Some(planned), Some(actual)) = (hand["planned"].as_array(), hand["live"].as_array())
        {
            growth = planned.len() == actual.len()
                && planned.iter().zip(actual).all(|(a, b)| {
                    a["sig"]["id"] == b["sig"]["id"]
                        && a["sig"]["upgradeCount"] == b["sig"]["upgradeCount"]
                })
                && planned.iter().zip(actual).any(|(a, b)| {
                    [
                        "dynamicGrowEffectIds",
                        "lessonHitAdd",
                        "lessonValueAdd",
                        "nonLessonGrowDeltas",
                    ]
                    .iter()
                    .any(|k| a["sig"][*k] != b["sig"][*k])
                });
        }
        differences.insert(
            0,
            json!({"kind":if growth {"card_growth_drift"} else {"hand_mismatch"},"reason":reason}),
        );
    } else if differences.is_empty() && !reason.is_empty() {
        differences.push(json!({"kind":"plan_invalidated","reason":reason}));
    }
    differences
}

pub(super) fn export(dir: &Path) -> PilotResult<Value> {
    let mut files = serde_json::Map::new();
    let mut paths = vec![dir.join("manifest.json"), dir.join("produce.jsonl")];
    for name in ["exams", "mismatches"] {
        let sub = dir.join(name);
        if sub.is_dir() {
            for file in fs::read_dir(sub)? {
                let path = file?.path();
                if matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("json" | "jsonl")
                ) {
                    paths.push(path);
                }
            }
        }
    }
    for path in paths.into_iter().filter(|p| p.is_file()) {
        let data = fs::read_to_string(&path)?;
        let value = if path.extension().is_some_and(|e| e == "jsonl") {
            Value::Array(
                data.lines()
                    .map(serde_json::from_str)
                    .collect::<Result<_, _>>()?,
            )
        } else {
            serde_json::from_str(&data)?
        };
        files.insert(
            path.strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/"),
            value,
        );
    }
    Ok(Value::Object(files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(raw: Value) -> ExamSolveResult {
        ExamSolveResult {
            mode: "open-gnrpa".into(),
            source: "open-gnrpa:plan-cache".into(),
            action: json!(["play", 0]),
            expected_score: Some(420.0),
            elapsed_ms: 0.0,
            rollouts: 0,
            seed_locked: true,
            raw,
        }
    }

    #[test]
    fn slice_keeps_original_plan_and_dispatched_actions_across_the_history_window() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let t = TraceRecorder::new(&root).unwrap();
        let m = MasterMeta {
            master_hash: Some("v5".into()),
            ..Default::default()
        };
        let opts = LiveExamStepOptions::default();
        let step = |method: &str, params: Value, reply: Value| {
            t.record_call(
                "lua",
                method,
                params,
                true,
                0,
                &GameSnapshot::default(),
                None,
                "ok".into(),
                Some(&reply),
            )
            .unwrap()
        };
        t.record_produce_event(
            json!({"kind":"produce_start","produceRunId":"resume","config":{"solverBudgetMs":100}}),
            &m,
        )
        .unwrap();
        step(
            "produce_exam_start",
            json!({"examNumber":2,"phase":"lesson","stepNumber":7}),
            Value::Null,
        );
        for turn in 1..=6 {
            let live = json!({"currentTurn":turn,"randomState":123,"hand":[{"id":"X"}]});
            let raw = if turn == 1 {
                json!({"actions":[0,0,0,0,0,0],"selects":[]})
            } else {
                json!({})
            };
            t.capture_solver(&live, &opts, &decision(raw), &m).unwrap();
            step(
                "exam_play",
                json!({"index":0}),
                json!({"message":"play requested for hand index 0"}),
            );
        }
        let live = json!({"currentTurn":7,"score":33,"randomState":44,"deck":[{"id":"Z"}]});
        let raw = json!({"driftReason":"score_drift (planned=21 live=33)", "scoreDiff":0,
            "plannedScore":33,"priorExpected":{"score":21,"randomState":43},"actions":[1,0]});
        let link = t.capture_solver(&live, &opts, &decision(raw), &m).unwrap();
        step(
            "exam_play",
            json!({"index":0}),
            json!({"message":"BUSY: exam is resolving an action"}),
        );
        let mut fallback = decision(json!({"fallbackReason":"exam already finished"}));
        fallback.expected_score = None;
        t.capture_solver(&live, &opts, &fallback, &m).unwrap();
        step(
            "produce_exam_result",
            json!({"examNumber":2,"score":419,"source":"lesson"}),
            Value::Null,
        );
        t.record_produce_event(json!({"kind":"produce_end","status":"completed"}), &m)
            .unwrap();
        let bundle: Value =
            serde_json::from_slice(&fs::read(t.export_bundle(None, None).unwrap()).unwrap())
                .unwrap();
        let files = &bundle["capture"];
        let slice = &files[link["mismatch"].as_str().unwrap()];
        assert_eq!(slice["kind"], "score_drift");
        assert_eq!(slice["expected"]["score"], 21);
        assert_eq!(slice["current"]["liveState"], live);
        assert_eq!(slice["differences"][1]["kind"], "rng_drift");
        assert_eq!(slice["manifest"]["masterHash"], "v5");
        assert_eq!(slice["produceRunId"], "resume");
        assert_eq!(slice["stepNumber"], 7);
        assert_eq!(slice["history"].as_array().unwrap().len(), 4);
        assert_eq!(
            slice["history"][3]["actions"][0]["reply"]["message"],
            "play requested for hand index 0"
        );
        assert_eq!(slice["planOrigin"]["turn"], 1);
        assert_eq!(
            slice["current"]["decision"]["raw"]["actions"],
            json!([1, 0])
        );
        assert_eq!(files["manifest.json"]["status"], "completed");
        let exam = files["exams/02_lesson.jsonl"].as_array().unwrap();
        assert_eq!(exam.len(), 17);
        assert_eq!(exam[16]["forecastActionNumber"], 7);
        assert_eq!(exam[16]["expectedScore"], 420.0);
        for kind in ["action_rejected", "final_score_drift"] {
            assert!(files
                .as_object()
                .unwrap()
                .values()
                .any(|v| v["kind"] == kind));
        }
        t.start_new_run("fresh").unwrap();
        let next = t
            .capture_solver(
                &live,
                &opts,
                &decision(json!({"fallbackReason":"no master"})),
                &m,
            )
            .unwrap();
        assert_eq!(next["actionNumber"], 1);
        assert_eq!(next["mismatchKind"], "solver_fallback");
        assert_ne!(next["produceRunId"], "resume");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn distinguish_growth_policy_bridge_turn_end_and_missing_data() {
        let live = json!({"currentTurn":3,"statusValues":{"lessonBuff":2}});
        let mut raw = json!({"priorExpected":{"currentTurn":4,"score":2,"randomState":99}});
        for reason in [
            "objective changed",
            "search budget increased",
            "drink availability changed",
        ] {
            raw["driftReason"] = json!(reason);
            assert!(compare(&live, &raw).is_empty());
        }
        raw["driftReason"] = Value::Null;
        raw["mode"] = json!("plan-cache-end-turn");
        assert!(compare(&live, &raw).is_empty());
        raw["mode"] = Value::Null;
        assert_eq!(compare(&live, &raw).len(), 1);
        raw["priorExpected"]["currentTurn"] = json!(3);
        assert!(compare(&live, &raw).is_empty());
        raw["handDrift"] = json!({"planned":[{"sig":{"id":"A","lessonHitAdd":1}}],
            "live":[{"sig":{"id":"A","lessonHitAdd":0}}]});
        assert_eq!(compare(&live, &raw)[0]["kind"], "card_growth_drift");
        raw["handDrift"]["live"][0]["sig"]["id"] = json!("B");
        assert_eq!(compare(&live, &raw)[0]["kind"], "hand_mismatch");
    }
}
