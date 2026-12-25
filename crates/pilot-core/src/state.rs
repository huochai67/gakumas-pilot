use std::collections::VecDeque;
use std::sync::RwLock;

use pilot_protocol::{BridgeEvent, BridgeEventKind, GameSnapshot};

/// Pure-function state reducer (inspired by `hiro-gakumas-hero`).
///
/// Rules:
/// - `None` fields in `incoming` mean "unobserved" and preserve the previous value.
/// - Higher-trust observations (`Memory > Screen > Inferred`) override lower-trust fields.
/// - If `incoming` is equal or higher trust, `Some(v)` updates the field.
pub fn reduce_snapshot(prev: &GameSnapshot, incoming: &GameSnapshot) -> GameSnapshot {
    let trust_ok = incoming.source >= prev.source || prev.ts_ms == 0;
    let pick = |old: &Option<String>, new: &Option<String>| -> Option<String> {
        if trust_ok && new.is_some() {
            new.clone()
        } else {
            old.clone().or_else(|| new.clone())
        }
    };
    let pick_bool = |old: Option<bool>, new: Option<bool>| -> Option<bool> {
        if trust_ok && new.is_some() {
            new
        } else {
            old.or(new)
        }
    };

    GameSnapshot {
        source: if trust_ok { incoming.source } else { prev.source },
        user_id: pick(&prev.user_id, &incoming.user_id),
        user_name: pick(&prev.user_name, &incoming.user_name),
        screen: pick(&prev.screen, &incoming.screen),
        screen_state: pick(&prev.screen_state, &incoming.screen_state),
        top_layer: pick(&prev.top_layer, &incoming.top_layer),
        layers_active: pick_bool(prev.layers_active, incoming.layers_active),
        // A new layer must establish its own readiness, never inherit the old sheet's.
        sheet_ready: if trust_ok && incoming.top_layer.is_some() && incoming.top_layer != prev.top_layer {
            incoming.sheet_ready
        } else {
            pick_bool(prev.sheet_ready, incoming.sheet_ready)
        },
        loading: pick_bool(prev.loading, incoming.loading),
        error_sheet_active: pick_bool(prev.error_sheet_active, incoming.error_sheet_active),
        adv_active: pick_bool(prev.adv_active, incoming.adv_active),
        maintenance: pick(&prev.maintenance, &incoming.maintenance),
        master_hash: pick(&prev.master_hash, &incoming.master_hash),
        frame_count: if trust_ok {
            incoming.frame_count.or(prev.frame_count)
        } else {
            prev.frame_count.or(incoming.frame_count)
        },
        ts_ms: incoming.ts_ms.max(prev.ts_ms),
    }
}

/// Apply a bridge push event onto the current `GameSnapshot` without extra roundtrips.
pub fn apply_event(prev: &GameSnapshot, ev: &BridgeEvent) -> GameSnapshot {
    let mut patch = GameSnapshot {
        source: prev.source,
        ts_ms: ev.ts_ms,
        ..Default::default()
    };
    let p = &ev.payload;
    match ev.kind {
        BridgeEventKind::StateChanged => {
            if let Ok(snap) = serde_json::from_value::<GameSnapshot>(p.clone()) {
                return reduce_snapshot(prev, &snap);
            }
            patch.screen = p.get("screen").and_then(|v| v.as_str()).map(str::to_string);
            patch.screen_state = p
                .get("screenState")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            patch.top_layer = p.get("topLayer").and_then(|v| v.as_str()).map(str::to_string);
            patch.layers_active = p.get("layersActive").and_then(|v| v.as_bool());
            patch.sheet_ready = p.get("sheetReady").and_then(|v| v.as_bool());
            patch.loading = p.get("loading").and_then(|v| v.as_bool());
            patch.error_sheet_active = p.get("errorSheetActive").and_then(|v| v.as_bool());
            patch.adv_active = p.get("advActive").and_then(|v| v.as_bool());
        }
        BridgeEventKind::LoadingChanged => {
            patch.loading = p.get("loading").and_then(|v| v.as_bool());
        }
        BridgeEventKind::LayerChanged => {
            patch.top_layer = p.get("topLayer").and_then(|v| v.as_str()).map(str::to_string);
            patch.layers_active = p.get("layersActive").and_then(|v| v.as_bool());
            patch.sheet_ready = p.get("sheetReady").and_then(|v| v.as_bool());
        }
        BridgeEventKind::ErrorSheet => {
            patch.error_sheet_active = p.get("active").and_then(|v| v.as_bool());
        }
        BridgeEventKind::AdvChanged => {
            patch.adv_active = p.get("active").and_then(|v| v.as_bool());
        }
        BridgeEventKind::ExamTurnReady
        | BridgeEventKind::PvpFormationApplied
        | BridgeEventKind::Heartbeat => {
            patch.frame_count = p.get("frameCount").and_then(|v| v.as_u64());
        }
    }
    reduce_snapshot(prev, &patch)
}

pub struct StateStore {
    inner: RwLock<StateStoreInner>,
    ring_capacity: usize,
}

struct StateStoreInner {
    current: GameSnapshot,
    recent_snapshots: VecDeque<GameSnapshot>,
    recent_events: VecDeque<BridgeEvent>,
}

impl StateStore {
    pub fn new(ring_capacity: usize) -> Self {
        Self {
            inner: RwLock::new(StateStoreInner {
                current: GameSnapshot::default(),
                recent_snapshots: VecDeque::with_capacity(ring_capacity),
                recent_events: VecDeque::with_capacity(ring_capacity),
            }),
            ring_capacity: ring_capacity.max(8),
        }
    }

    pub fn current(&self) -> GameSnapshot {
        self.inner.read().unwrap().current.clone()
    }

    pub fn update(&self, incoming: GameSnapshot) -> GameSnapshot {
        let mut guard = self.inner.write().unwrap();
        let next = reduce_snapshot(&guard.current, &incoming);
        guard.current = next.clone();
        if guard.recent_snapshots.len() >= self.ring_capacity {
            guard.recent_snapshots.pop_front();
        }
        guard.recent_snapshots.push_back(next.clone());
        next
    }

    pub fn push_event(&self, ev: BridgeEvent) -> GameSnapshot {
        let mut guard = self.inner.write().unwrap();
        let next = apply_event(&guard.current, &ev);
        guard.current = next.clone();
        if guard.recent_events.len() >= self.ring_capacity {
            guard.recent_events.pop_front();
        }
        guard.recent_events.push_back(ev);
        if guard.recent_snapshots.len() >= self.ring_capacity {
            guard.recent_snapshots.pop_front();
        }
        guard.recent_snapshots.push_back(next.clone());
        next
    }

    pub fn recent_snapshots(&self) -> Vec<GameSnapshot> {
        self.inner
            .read()
            .unwrap()
            .recent_snapshots
            .iter()
            .cloned()
            .collect()
    }

    pub fn recent_events(&self) -> Vec<BridgeEvent> {
        self.inner
            .read()
            .unwrap()
            .recent_events
            .iter()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pilot_protocol::ObservationSource;

    #[test]
    fn none_does_not_overwrite_existing_fields() {
        let prev = GameSnapshot {
            source: ObservationSource::Memory,
            screen: Some("home".into()),
            loading: Some(false),
            ts_ms: 100,
            ..Default::default()
        };
        let patch = GameSnapshot {
            source: ObservationSource::Memory,
            loading: Some(true),
            ts_ms: 200,
            ..Default::default()
        };
        let next = reduce_snapshot(&prev, &patch);
        assert_eq!(next.screen.as_deref(), Some("home"));
        assert_eq!(next.loading, Some(true));
        assert_eq!(next.ts_ms, 200);
    }

    #[test]
    fn a_replacement_sheet_is_not_ready_until_observed() {
        let initial = GameSnapshot {
            top_layer: Some("Reward".into()), sheet_ready: Some(true), ..Default::default()
        };
        let mut ev = BridgeEvent {
            seq: 1, ts_ms: 1, kind: BridgeEventKind::LayerChanged,
            payload: serde_json::json!({"topLayer": "Confirm", "layersActive": true}),
        };
        let next = apply_event(&initial, &ev);
        assert_eq!(next.sheet_ready, None);
        ev.payload = serde_json::json!({"topLayer": "Confirm", "sheetReady": true});
        assert_eq!(apply_event(&next, &ev).sheet_ready, Some(true));
    }

    #[test]
    fn lower_trust_does_not_clobber_memory() {
        let prev = GameSnapshot {
            source: ObservationSource::Memory,
            screen: Some("pvp".into()),
            ts_ms: 100,
            ..Default::default()
        };
        let inferred = GameSnapshot {
            source: ObservationSource::Inferred,
            screen: Some("home".into()),
            ts_ms: 150,
            ..Default::default()
        };
        let next = reduce_snapshot(&prev, &inferred);
        assert_eq!(next.screen.as_deref(), Some("pvp"));
    }
}
