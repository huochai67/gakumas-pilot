//! Reproduce the queued prediction at a recorded decision, without a game or a new search.
use anyhow::Context;
use pilot_core::{solver::live_exam_to_open_snapshot, MasterManager};
use serde_json::{json, Value};
use std::{env, fs, path::PathBuf};

fn main() -> anyhow::Result<()> {
    let mut args = env::args_os().skip(1);
    let path = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("expected mismatch file path"))?;
    let pack = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data/master.gkmp"));
    let slice: Value = serde_json::from_slice(&fs::read(path)?)?;
    let origin = &slice["planOrigin"];
    let expected = &slice["expected"];
    let live = &slice["current"]["liveState"];
    let raw = &origin["decision"]["raw"];
    let manager = MasterManager::new(pack);
    let meta = manager.load_cached()?;
    if let Some(hash) = origin["versions"]["masterHash"]
        .as_str()
        .or_else(|| slice["manifest"]["masterHash"].as_str())
    {
        anyhow::ensure!(
            meta.master_hash.as_deref() == Some(hash),
            "Master version mismatch"
        );
    }
    let master = manager.master()?;
    if slice["kind"] == "solver_fallback" {
        anyhow::ensure!(live["active"] == true, "no active board in fallback slice");
        let opts: pilot_core::LiveExamStepOptions =
            serde_json::from_value(slice["current"]["options"].clone())?;
        let snap = live_exam_to_open_snapshot(live, opts.use_drinks.unwrap_or(true));
        let result = engine_core::OpenGnrpaSession::new()
            .step(
                &master,
                &snap,
                &engine_core::SolveOptions {
                    budget_ms: opts.budget_ms.max(50),
                    threads: opts.threads.max(1),
                    level: 2,
                    inner_iter: 20,
                    seed: 1,
                    objective: opts.resolve_objective(),
                },
            )
            .map_err(anyhow::Error::msg)?;
        println!(
            "{}",
            json!({"kind":"fallback_probe","currentTurn":snap.current_turn,
            "recordedLimit":live["limitTurn"],"effectiveLimit":snap.limit_turn,
            "action":result.action.to_wire_json(),"expectedScore":result.expected_score,
            "source":result.source.as_str()})
        );
        return Ok(());
    }
    let actions: Vec<i32> = serde_json::from_value(raw["actions"].clone())
        .map_err(|_| anyhow::anyhow!("no recorded Open-GNRPA plan"))?;
    let remaining = expected["remainingMoves"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("no queued prediction for this slice"))?
        as usize;
    anyhow::ensure!(
        remaining > 0 && remaining <= actions.len(),
        "invalid remainingMoves"
    );
    let index = actions.len() - remaining;
    let root = live_exam_to_open_snapshot(
        &origin["liveState"],
        origin["options"]["useDrinks"].as_bool().unwrap_or(true),
    );
    let (mut board, _) = root.build_engine(&master).map_err(anyhow::Error::msg)?;
    let full;
    let history = if let Some(log) = args.next() {
        full = fs::read_to_string(log)?
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<Vec<Value>, _>>()?;
        anyhow::ensure!(
            full.iter()
                .any(|r| r["kind"] == "solver_step" && r["decisionId"] == origin["decisionId"]),
            "exam does not contain this plan"
        );
        &full
    } else {
        slice["history"]
            .as_array()
            .context("missing decision history")?
    };
    let mut zone_diffs = vec![];
    let count = actions.len();
    for (i, code) in actions.into_iter().take(index).enumerate() {
        // Overlay and manual end-turn prompts are extra live inputs. Only
        // compare at matching plan positions, never by a raw click count.
        if let Some(step) = history.iter().find(|s| {
            let d = &s["decision"]["raw"];
            let n = s["actionNumber"].as_u64();
            n > origin["actionNumber"].as_u64()
                && n < slice["actionNumber"].as_u64()
                && d["mode"] == "plan-cache"
                && d["priorExpected"]["remainingMoves"] == count - i
        }) {
            let state = &step["liveState"];
            for zone in ["hand", "deck", "grave", "lost", "hold"] {
                let Some(cards) = state[zone].as_array() else {
                    continue;
                };
                let actual: Vec<_> = cards
                    .iter()
                    .map(|c| json!([c["id"], c["upgradeCount"]]))
                    .collect();
                let simulated: Vec<_> = board
                    .pools
                    .get(zone)
                    .iter()
                    .map(|&h| {
                        let c = board.card_at(h);
                        json!([c.id(), c.upgrade_count()])
                    })
                    .collect();
                if actual != simulated {
                    let first = actual
                        .iter()
                        .zip(&simulated)
                        .position(|(a, b)| a != b)
                        .unwrap_or(actual.len().min(simulated.len()));
                    zone_diffs.push(json!({"turn":state["currentTurn"],"actionNumber":step["actionNumber"],
                        "zone":zone,"firstIndex":first,"live":actual.get(first),"simulated":simulated.get(first),
                        "liveCount":actual.len(),"simulatedCount":simulated.len()}));
                }
            }
        }
        let choices = match raw["selects"].get(i) {
            Some(v) if !v.is_null() => serde_json::from_value(v.clone())?,
            _ => vec![],
        };
        board
            .step_with_selects(code, choices)
            .map_err(anyhow::Error::msg)?;
    }
    let hand: Vec<_> = board
        .pools
        .hand
        .iter()
        .map(|&h| {
            let card = board.card_at(h);
            json!([card.id(), card.upgrade_count()])
        })
        .collect();
    let replay = json!({"hand":hand,"currentTurn":board.turn,"randomState":board.rng,
        "score":board.score_of(),"stamina":board.stamina,"remainingPlays":board.remaining_plays(),
        "block":board.block});
    let mismatches: Vec<_> = replay
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, v)| !expected[k.as_str()].is_null() && expected[k.as_str()] != **v)
        .map(|(k, _)| k)
        .collect();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "kind":slice["kind"],"movesReplayed":index,"changedPredictionFields":mismatches,
            "replay":replay,"live":{"hand":live_exam_to_open_snapshot(live,true).hand_signature(),
                "randomState":live["randomState"], "score":live["score"],"stamina":live["stamina"]},
            "differences":slice["differences"], "priorZoneDifferences":zone_diffs
        }))?
    );
    anyhow::ensure!(
        mismatches.is_empty(),
        "replay disagrees with captured prediction"
    );
    Ok(())
}
