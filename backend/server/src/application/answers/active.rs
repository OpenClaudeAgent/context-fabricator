use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{Arc, Mutex, PoisonError},
};

use uuid::Uuid;

use super::AnswerPhase;

#[derive(Clone, Default)]
pub(crate) struct ActiveAnswers(Arc<Mutex<HashMap<Uuid, AnswerPhase>>>);

impl ActiveAnswers {
    pub(crate) fn register(&self, id: Uuid) -> Option<ActiveAnswer> {
        let mut phases = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Entry::Vacant(entry) = phases.entry(id) {
            entry.insert(AnswerPhase::Preparing);
            Some(ActiveAnswer {
                answers: self.clone(),
                id,
            })
        } else {
            None
        }
    }

    pub(crate) fn phase(&self, id: Uuid) -> Option<AnswerPhase> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .copied()
    }
}

pub(crate) struct ActiveAnswer {
    answers: ActiveAnswers,
    id: Uuid,
}

impl ActiveAnswer {
    pub(crate) fn id(&self) -> Uuid {
        self.id
    }

    pub(crate) fn report(&self, phase: AnswerPhase) {
        self.answers
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(self.id, phase);
    }
}

impl Drop for ActiveAnswer {
    fn drop(&mut self) {
        self.answers
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}
