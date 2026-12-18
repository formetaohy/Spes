use spes_data::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Machine {
    initial: String,
    transitions: BTreeMap<String, BTreeMap<String, String>>,
}

impl Machine {
    pub fn parse(name: &str, value: &Value) -> Self {
        let table = value.as_table();
        for key in table.keys() {
            assert!(
                matches!(key.as_str(), "initial" | "transitions"),
                "unknown machine property {key:?} on {name:?}"
            );
        }
        let initial = table
            .get("initial")
            .unwrap_or_else(|| panic!("machine {name:?} defines an initial state"))
            .as_text()
            .to_string();
        let transition_table = table
            .get("transitions")
            .unwrap_or_else(|| panic!("machine {name:?} defines transitions"))
            .as_table();
        assert!(
            !transition_table.is_empty(),
            "machine {name:?} declares at least one state"
        );
        let states: Vec<&String> = transition_table.keys().collect();
        let mut transitions = BTreeMap::new();
        for (state, events) in transition_table {
            let events = events.as_table();
            let mut targets = BTreeMap::new();
            for (event, target) in events {
                assert!(
                    !event.is_empty(),
                    "machine {name:?} declares a non-empty event"
                );
                let target = target.as_text().to_string();
                assert!(
                    states.contains(&&target),
                    "machine {name:?} transition {state}.{event} targets the unknown state {target:?}"
                );
                targets.insert(event.clone(), target);
            }
            transitions.insert(state.clone(), targets);
        }
        assert!(
            transitions.contains_key(&initial),
            "machine {name:?} initial state {initial:?} is declared in transitions"
        );
        Self {
            initial,
            transitions,
        }
    }

    pub fn initial(&self) -> &str {
        &self.initial
    }

    pub fn states(&self) -> impl Iterator<Item = &str> {
        self.transitions.keys().map(String::as_str)
    }

    pub fn transition(&self, state: &str, event: &str) -> &str {
        let events = self
            .transitions
            .get(state)
            .unwrap_or_else(|| panic!("state {state:?} is not declared in this machine"));
        events
            .get(event)
            .unwrap_or_else(|| panic!("event {event:?} is not handled in state {state:?}"))
    }

    pub fn has_transition(&self, state: &str, event: &str) -> bool {
        self.transitions
            .get(state)
            .is_some_and(|events| events.contains_key(event))
    }

    pub fn has_event(&self, event: &str) -> bool {
        self.transitions
            .values()
            .any(|events| events.contains_key(event))
    }
}
