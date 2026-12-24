use pilot_core::{HandoffMode, MockBackend, PilotConfig, PilotEngine};
use pilot_lua::LuaRunner;
use serde_json::json;
use std::{fs, path::PathBuf, sync::Arc};

#[tokio::test]
async fn effort_preview_matches_live_options_without_game_calls_or_config_writes() {
    let dir = std::env::temp_dir().join(format!("pilot_effort_{}", std::process::id()));
    let cfg = PilotConfig {
        config_dir: dir.join("config"),
        runs_dir: dir.join("runs"),
        data_dir: dir.join("data"),
        master_pack_path: dir.join("missing.gkmp"),
        ..Default::default()
    };
    let backend = Arc::new(MockBackend::new());
    let engine = PilotEngine::new(cfg, backend.clone(), HandoffMode::CliFailFast).unwrap();
    let runner = LuaRunner::new(
        engine,
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts"),
    );
    let manifests = runner.discover_manifests().unwrap();
    for id in ["produce.run", "events.tower"] {
        let task = manifests.iter().find(|m| m.id == id).unwrap();
        assert_eq!(task.config_defaults["solverEffort"], "auto");
        assert_eq!(task.config_defaults["solverBudgetMs"], 0);
    }
    let preview = r#"
        local effort = require("lib.solver_effort")
        local config = require("produce.config")
        local exam = require("produce.exam_loop")
        local rows = effort.preview(snapshot)
        local states = {
            lesson  = {stepType="LessonVocal"},
            midterm = {stepType="AuditionMid1",vocalBonusPermil=5000},
            final   = {stepType="AuditionFinal",danceBonusPermil=5000},
        }
        local cfg = config.resolve(snapshot, nil, {})
        local expected = {lesson="fast", midterm="balanced", final="deep", tower="deep"}
        for _, row in ipairs(rows) do
            local phase = row.phase
            local opts = phase=="tower" and effort.options(cfg, phase)
                or exam.build_solve_opts(states[phase],cfg)
            local choice = snapshot.solverEffort
            assert(row.effort == (choice == "auto" and expected[phase] or choice))
            assert(opts.mode=="open-gnrpa" and opts.effort==row.effort and opts.effortPhase==phase)
            assert(opts.budgetMs==(phase=="tower" and 1500 or 350))
            assert(row.budgetMs>=50 and row.budgetMs<=30000 and row.samples==0)
        end
        return rows
    "#;
    for scope in ["produce", "tower"] {
        for effort in ["auto", "fast", "balanced", "deep", "max"] {
            let preview = runner
                .eval_offline(preview, &json!({"scope":scope,"solverEffort":effort}))
                .await
                .unwrap();
            let phases: Vec<_> = preview
                .result
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["phase"].as_str().unwrap())
                .collect();
            if scope == "tower" {
                assert_eq!(phases, ["tower"]);
            } else {
                assert_eq!(phases, ["lesson", "midterm", "final"]);
            }
        }
    }
    assert!(runner.config_store().list().unwrap().is_empty());
    assert!(backend.recorded_calls().await.is_empty());

    runner
        .eval_snippet(
            r#"
        local produce = require("produce.run_produce")
        local config = require("produce.config")
        local exam = require("produce.exam_loop")
        local saved = {solverBudgetMs=456, finalTargetScore=21000}
        pilot.config.save("produce.run",saved)
        pilot.read.exam_state=function()
            return {active=true,stepType="AuditionFinal",vocalBonusPermil=5000}
        end
        pilot.solver.exam_session_step=function(_, opts) return opts end
        local function solve(args)
            args.mode="solve"
            local opts=produce.run({args=args})
            assert(opts.targetScore==21000 and opts.useDrinks==true)
            return opts
        end
        local fixed=solve({})
        assert(fixed.budgetMs==456 and not fixed.effort and not fixed.effortPhase)
        assert(solve({solverEffort="fast"}).effort=="fast")
        assert(solve({solverEffort="auto"}).effort=="deep")
        assert(solve({solverBudgetMs=0}).effort=="deep")
        for _,ms in ipairs({50,456,30000}) do
            local manual=solve({solverEffort="max",solverBudgetMs=ms})
            assert(manual.budgetMs==ms and not manual.effort and not manual.effortPhase)
        end
        local stored=pilot.config.read("produce.run")
        assert(stored.solverBudgetMs==456 and stored.solverEffort==nil)
        -- Full produce forwards the resolved settings into an embedded exam.
        local cfg=config.resolve({solverEffort="balanced"})
        local nested=config.resolve(cfg)
        local opts=exam.build_solve_opts(pilot.read.exam_state(),nested,cfg)
        assert(opts.effort=="balanced" and opts.effortPhase=="final")
        for _,ms in ipairs({-1,49,50.1,30001,"350",false}) do
            assert(not pcall(config.resolve,{solverBudgetMs=ms}))
        end
        assert(not pcall(config.resolve,{solverEffort="bad"}))
        assert(not pcall(config.resolve,{},nil,{solverEffort="bad"}))
        assert(not pcall(config.resolve,{},nil,{solverBudgetMs=1}))
    "#,
            false,
        )
        .await
        .unwrap();
    assert!(backend.recorded_calls().await.is_empty());
    fs::remove_dir_all(dir).unwrap();
}
