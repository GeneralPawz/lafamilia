//! The first steps in a new household: what makes the app useful soonest,
//! each ticked off by itself once the family has done it.

use std::collections::HashSet;

use crate::home::{KIND, text};
use crate::{Core, CoreError};

const KEY_HIDDEN: &str = "first_steps_hidden";

/// Each step and the kind of record that shows it is done; inviting shows
/// in the members instead.
const STEPS: [(&str, &str); 6] = [
    ("invite", ""),
    ("task", "task"),
    ("shopping", "entry"),
    ("event", "event"),
    ("home", "room"),
    ("recipe", "recipe"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FirstStep {
    /// `invite`, `task`, `shopping`, `event`, `home` or `recipe`.
    pub id: String,
    pub done: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The first steps, in the order that makes sense. Empty once all are
    /// done, and once somebody on this phone does not want to see them.
    pub fn first_steps(&self, space: String) -> Result<Vec<FirstStep>, CoreError> {
        if self.local.get::<bool>(KEY_HIDDEN)?.is_some() {
            return Ok(Vec::new());
        }
        let kinds: HashSet<String> = self
            .local
            .records(&space)?
            .iter()
            .filter_map(|(_, record)| text(record, KIND))
            .collect();
        let company = self
            .households()?
            .iter()
            .any(|household| household.shared_space == space && household.members.len() > 1);
        let steps: Vec<FirstStep> = STEPS
            .iter()
            .map(|(id, kind)| FirstStep {
                id: (*id).to_owned(),
                done: if kind.is_empty() {
                    company
                } else {
                    kinds.contains(*kind)
                },
            })
            .collect();
        Ok(if steps.iter().all(|step| step.done) {
            Vec::new()
        } else {
            steps
        })
    }

    /// This phone shows the first steps no more.
    pub fn hide_first_steps(&self) -> Result<(), CoreError> {
        self.local.set(KEY_HIDDEN, &true)
    }
}
