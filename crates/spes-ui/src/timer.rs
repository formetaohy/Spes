use super::{Ui, UiResources};
use spes_data::{Store, Value};
use spes_document::{Document, TimerSpec};
use std::collections::BTreeMap;

pub(crate) struct TimerState {
    spec: TimerSpec,
    remaining_ms: f64,
    done: bool,
    count: u64,
    enabled: bool,
}

pub(crate) fn initial_states(document: &Document, store: &Store) -> BTreeMap<String, TimerState> {
    let mut timers = BTreeMap::new();
    for (name, spec) in document.timers() {
        let enabled = spec.enabled().resolve_scoped(store, None).as_bool();
        timers.insert(
            name.clone(),
            TimerState {
                spec: spec.clone(),
                remaining_ms: spec.delay_ms(),
                done: false,
                count: 0,
                enabled,
            },
        );
    }
    timers
}

impl Ui {
    pub fn restart_timer(&mut self, name: &str) -> bool {
        let Some(state) = self.timers.get_mut(name) else {
            return false;
        };
        state.remaining_ms = state.spec.delay_ms();
        state.done = false;
        state.count = 0;
        true
    }

    pub fn next_timer_deadline(&self) -> Option<f64> {
        let mut earliest: Option<f64> = None;
        for state in self.timers.values() {
            if state.done {
                continue;
            }
            let enabled = state
                .spec
                .enabled()
                .resolve_scoped(&self.store, None)
                .as_bool();
            if !enabled {
                continue;
            }
            let remaining = if state.enabled {
                state.remaining_ms
            } else {
                state.spec.delay_ms()
            };
            let seconds = remaining.max(0.0) / 1000.0;
            earliest = Some(earliest.map_or(seconds, |current| current.min(seconds)));
        }
        earliest
    }

    pub(crate) fn advance_timers_with(&mut self, resources: &mut UiResources, seconds: f32) {
        if self.timers.is_empty() {
            return;
        }
        let elapsed_ms = f64::from(seconds) * 1000.0;
        let mut fires = Vec::new();
        for (name, state) in self.timers.iter_mut() {
            let enabled = state
                .spec
                .enabled()
                .resolve_scoped(&self.store, None)
                .as_bool();
            if enabled != state.enabled {
                state.enabled = enabled;
                if enabled {
                    state.remaining_ms = state.spec.delay_ms();
                    state.done = false;
                    state.count = 0;
                }
            }
            if !state.enabled || state.done {
                continue;
            }
            state.remaining_ms -= elapsed_ms;
            if state.remaining_ms <= 0.0 {
                state.count += 1;
                let mut payload = BTreeMap::new();
                payload.insert("name".to_string(), Value::Text(name.clone()));
                payload.insert("count".to_string(), Value::Int(state.count as i64));
                fires.push((state.spec.action().to_string(), Value::Table(payload)));
                if let Some(interval) = state.spec.interval_ms() {
                    let overshoot = -state.remaining_ms;
                    let remainder = overshoot % interval;
                    state.remaining_ms = if remainder > 0.0 {
                        interval - remainder
                    } else {
                        interval
                    };
                } else {
                    state.done = true;
                    state.remaining_ms = 0.0;
                }
            }
        }
        for (action, payload) in fires {
            self.invoke_action_payload_untracked_with(resources, &action, None, Some(payload));
        }
    }
}
