//! Convert a requested amount of Open-GNRPA work into a time slice.
//! The upstream solver still owns the search, its deadline and the plan cache.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Fast,
    Balanced,
    Deep,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffortPhase {
    Lesson,
    Midterm,
    Final,
    Tower,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffortEstimate {
    pub phase: EffortPhase,
    pub effort: Effort,
    pub threads: usize,
    pub budget_ms: u64,
    pub target_steps: u64,
    pub samples: u32,
}

// The four targets scale the same unit of work. Bounds limit waiting on slower
// machines and keep short slices usable on faster machines. These are tuning
// parameters, not guarantees about the number of steps or the resulting score.
impl Effort {
    fn estimate(self, phase: EffortPhase, threads: usize, rate: Option<&Rate>) -> EffortEstimate {
        let (target_steps, cold_ms, min_ms, max_ms) = match self {
            Self::Fast => (1_250_000, 100, 50, 400),
            Self::Balanced => (5_000_000, 350, 100, 1_400),
            Self::Deep => (20_000_000, 1_500, 350, 6_000),
            Self::Max => (60_000_000, 4_500, 1_000, 12_000),
        };
        let ms = rate.map_or(cold_ms, |r| {
            (target_steps as f64 / r.steps_per_ms).round() as u64
        });
        EffortEstimate {
            phase,
            effort: self,
            threads,
            target_steps,
            budget_ms: ms.clamp(min_ms, max_ms),
            samples: rate.map_or(0, |r| r.samples),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rate {
    phase: EffortPhase,
    threads: usize,
    steps_per_ms: f64,
    samples: u32,
}

#[derive(Serialize, Deserialize)]
struct Profile {
    version: String,
    rates: Vec<Rate>,
}

impl Default for Profile {
    fn default() -> Self {
        // A different engine, CPU concurrency or build profile can have a very
        // different throughput. Do not store machine IDs or any exam data.
        Self {
            version: format!(
                "v1-{}-{}-{}-{}",
                env!("PILOT_ENGINE_REV"),
                std::env::consts::ARCH,
                cfg!(debug_assertions),
                std::thread::available_parallelism().map_or(0, usize::from)
            ),
            rates: Vec::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct Calibration {
    path: Option<PathBuf>,
    profile: Mutex<Profile>,
}

impl Calibration {
    pub(super) fn load(dir: &Path) -> Self {
        let path = dir.join("open-gnrpa-calibration.json");
        let empty = Profile::default();
        let profile = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Profile>(&bytes).ok())
            .filter(|p| p.version == empty.version && p.rates.len() <= 4 * 32)
            .filter(|p| {
                p.rates.iter().all(|r| {
                    r.steps_per_ms.is_finite()
                        && r.steps_per_ms > 0.
                        && r.samples > 0
                        && (1..=32).contains(&r.threads)
                })
            })
            .unwrap_or(empty);
        Self {
            path: Some(path),
            profile: Mutex::new(profile),
        }
    }

    pub(super) fn estimate(
        &self,
        effort: Effort,
        phase: EffortPhase,
        threads: usize,
    ) -> EffortEstimate {
        let threads = threads.clamp(1, 32);
        let profile = self.profile.lock().unwrap();
        let rate = profile
            .rates
            .iter()
            .find(|r| r.phase == phase && r.threads == threads);
        effort.estimate(phase, threads, rate)
    }

    pub(super) fn observe(&self, quote: EffortEstimate, source: &str, raw: &Value) {
        // Only the native search timer measures the work counted in raw.steps.
        // Endgame proofs, short circuits and scheduler stalls bias this estimate.
        if !matches!(source, "open-gnrpa:plan-solve" | "open-gnrpa:plan-replan")
            || raw["provenOptimal"] == true
            || raw["fallbackReason"].is_string()
            || raw["rollouts"].as_u64().unwrap_or(0) == 0
        {
            return;
        }
        let (Some(steps), Some(elapsed)) = (raw["steps"].as_u64(), raw["elapsedMs"].as_f64())
        else {
            return;
        };
        let fraction = elapsed / quote.budget_ms as f64;
        if steps == 0 || !(0.9..=1.25).contains(&fraction) {
            return;
        }
        let sample = steps as f64 / elapsed;
        let mut profile = self.profile.lock().unwrap();
        let phase = quote.phase;
        let threads = quote.threads;
        if let Some(rate) = profile
            .rates
            .iter_mut()
            .find(|r| r.phase == phase && r.threads == threads)
        {
            // Smooth changes in background load and bound a single unusual board's influence.
            let prior = rate.steps_per_ms;
            rate.steps_per_ms = prior * 0.75 + sample.clamp(prior * 0.5, prior * 2.) * 0.25;
            rate.samples = rate.samples.saturating_add(1);
        } else {
            profile.rates.push(Rate {
                phase,
                threads,
                steps_per_ms: sample,
                samples: 1,
            });
        }
        if let Some(path) = &self.path {
            if let Err(error) = save(path, &profile) {
                tracing::warn!(%error, "could not persist Open-GNRPA calibration");
            }
        }
    }
}

fn save(path: &Path, profile: &Profile) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec(profile)?;
    let result = fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::{validate_live_exam_step_options, ExamSessionState, LiveExamStepOptions};
    use super::*;
    use serde_json::json;

    fn result(ms: u64, steps: u64) -> Value {
        json!({"steps": steps, "elapsedMs": ms, "rollouts": 7000, "provenOptimal": false})
    }

    #[test]
    fn steps_determine_bounded_time_across_machines_and_tiers() {
        let budgets = |steps_per_ms: u64| {
            let calibration = Calibration::default();
            let cold = calibration.estimate(Effort::Balanced, EffortPhase::Midterm, 8);
            assert_eq!((cold.samples, cold.budget_ms), (0, 350));
            calibration.observe(
                cold,
                "open-gnrpa:plan-solve",
                &result(350, 350 * steps_per_ms),
            );
            assert_eq!(
                calibration
                    .estimate(Effort::Balanced, EffortPhase::Final, 8)
                    .samples,
                0
            );
            assert_eq!(
                calibration
                    .estimate(Effort::Balanced, EffortPhase::Midterm, 4)
                    .samples,
                0
            );
            [Effort::Fast, Effort::Balanced, Effort::Deep, Effort::Max].map(|tier| {
                calibration
                    .estimate(tier, EffortPhase::Midterm, 8)
                    .budget_ms
            })
        };
        assert_eq!(budgets(10_000), [125, 500, 2000, 6000]);
        assert_eq!(budgets(20_000), [63, 250, 1000, 3000]);
        assert_eq!(budgets(1), [400, 1400, 6000, 12000]);
        assert_eq!(budgets(10_000_000), [50, 100, 350, 1000]);
    }

    #[test]
    fn only_completed_searches_train_the_estimate() {
        let calibration = Calibration::default();
        let estimate = || calibration.estimate(Effort::Deep, EffortPhase::Tower, 16);
        let cold = estimate();
        let good = result(1500, 15_000_000);
        for source in [
            "open-gnrpa:plan-cache",
            "open-gnrpa:plan-select",
            "seedlock-fast:plan-solve",
            "game-forecast",
        ] {
            calibration.observe(cold, source, &good);
        }
        for bad in [
            result(1500, 0),
            result(700, 7_000_000),
            result(2500, 7_000_000),
            json!({"rollouts":1,"elapsedMs":1500}),
            json!({"steps":100,"rollouts":0,"elapsedMs":1500}),
            json!({"steps":100,"rollouts":1,"elapsedMs":1500,"provenOptimal":true}),
            json!({"steps":100,"rollouts":1,"elapsedMs":1500,"fallbackReason":"rejected"}),
        ] {
            calibration.observe(cold, "open-gnrpa:plan-solve", &bad);
        }
        assert_eq!(estimate(), cold);
        calibration.observe(cold, "open-gnrpa:plan-solve", &good);
        assert_eq!((estimate().samples, estimate().budget_ms), (1, 2000));
        calibration.observe(cold, "open-gnrpa:plan-replan", &result(1500, 500_000_000));
        assert_eq!((estimate().samples, estimate().budget_ms), (2, 1600));
    }

    #[test]
    fn preview_is_read_only_and_profiles_survive_restart_but_not_incompatible_versions() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let calibration = Calibration::load(&dir);
        let cold = calibration.estimate(Effort::Fast, EffortPhase::Lesson, 4);
        assert!(!dir.exists());
        calibration.observe(cold, "open-gnrpa:plan-solve", &result(100, 500_000));
        let reload = || Calibration::load(&dir).estimate(Effort::Fast, EffortPhase::Lesson, 4);
        assert_eq!((reload().samples, reload().budget_ms), (1, 250));
        let path = calibration.path.as_ref().unwrap();
        let mut json: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        json["version"] = json!("old");
        fs::write(path, json.to_string()).unwrap();
        assert_eq!(reload(), cold);
        fs::write(path, "malformed").unwrap();
        assert_eq!(reload(), cold);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_measurements_never_reprice_a_cached_plan() {
        let calibration = Calibration::default();
        let mut session = ExamSessionState::default();
        let mut opts = LiveExamStepOptions {
            effort: Some(Effort::Balanced),
            effort_phase: Some(EffortPhase::Midterm),
            budget_ms: 777,
            threads: 8,
            ..Default::default()
        };
        assert_eq!(session.open_budget(&opts, &calibration), 350);
        calibration.observe(
            session.effort.unwrap(),
            "open-gnrpa:plan-solve",
            &result(350, 3_500_000),
        );
        assert_eq!(session.open_budget(&opts, &calibration), 350);
        assert_eq!(opts.budget_ms, 777);
        session.reset();
        assert_eq!(session.open_budget(&opts, &calibration), 500);
        opts.effort = Some(Effort::Deep);
        assert_eq!(session.open_budget(&opts, &calibration), 2000);
        opts.effort = None;
        opts.effort_phase = None;
        assert_eq!(session.open_budget(&opts, &calibration), 777);
        assert!(session.effort.is_none());
    }

    #[test]
    fn the_caller_must_opt_in_to_a_concrete_open_effort() {
        for mode in ["seedlock-fast", "auto", "ismcts", "gnrpa"] {
            let mut opts = LiveExamStepOptions {
                mode: mode.into(),
                ..Default::default()
            };
            assert!(validate_live_exam_step_options(&opts).is_ok());
            opts.effort = Some(Effort::Fast);
            opts.effort_phase = Some(EffortPhase::Lesson);
            assert!(validate_live_exam_step_options(&opts).is_err());
        }
        for invalid in [json!({"effort":"fast"}), json!({"effortPhase":"tower"})] {
            let opts = serde_json::from_value(invalid).unwrap();
            assert!(validate_live_exam_step_options(&opts).is_err());
        }
        assert!(serde_json::from_value::<LiveExamStepOptions>(json!({"effort":"auto"})).is_err());
        let legacy: LiveExamStepOptions = serde_json::from_value(json!({"budgetMs":456})).unwrap();
        assert_eq!(legacy.budget_ms, 456);
        assert!(serde_json::to_value(legacy)
            .unwrap()
            .get("effort")
            .is_none());
    }
}
