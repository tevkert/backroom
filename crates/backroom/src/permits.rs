//! Per-actor process permits: a small semaphore per actor, shared by uploads and Explore, so one
//! actor can't take every slot of a panel-wide limit.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::Semaphore;

/// Past this many entries, idle semaphores are dropped on the next lookup.
const PRUNE_ABOVE: usize = 1024;

/// Each actor's own semaphore, created on first use and keyed by `kind:id`.
#[derive(Debug, Default)]
pub(crate) struct ActorPermits {
    /// Each semaphore with the permits it was created with, which tells an idle one apart.
    actors: Mutex<HashMap<String, (Arc<Semaphore>, usize)>>,
}

impl ActorPermits {
    /// The semaphore of `key` with `slots` permits, created on first use. Idle ones are dropped
    /// once the map grows past 1,024 entries; one with a permit taken, or a handle held elsewhere,
    /// is kept, so a pruned entry never resets a limit that is in use.
    pub(crate) fn get(&self, key: &str, slots: u32) -> Arc<Semaphore> {
        let slots = usize::try_from(slots).unwrap_or(1);
        let mut actors = self.actors.lock().unwrap_or_else(PoisonError::into_inner);
        if actors.len() > PRUNE_ABOVE {
            actors.retain(|_, (semaphore, capacity)| {
                Arc::strong_count(semaphore) > 1 || semaphore.available_permits() < *capacity
            });
        }
        Arc::clone(
            &actors
                .entry(key.to_owned())
                .or_insert_with(|| (Arc::new(Semaphore::new(slots)), slots))
                .0,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_semaphore_per_key_and_busy_ones_survive_pruning() {
        let permits = ActorPermits::default();
        let first = permits.get("human:1", 2);
        assert!(Arc::ptr_eq(&first, &permits.get("human:1", 2)));
        let held = Arc::clone(&first).try_acquire_owned().unwrap();
        for n in 0..=PRUNE_ABOVE {
            let _ = permits.get(&format!("agent:{n}"), 1);
        }
        let _ = permits.get("agent:last", 1);
        // The held semaphore is still the same one, with one permit taken.
        assert!(Arc::ptr_eq(&first, &permits.get("human:1", 2)));
        assert_eq!(first.available_permits(), 1);
        drop(held);
    }

    /// Idleness is judged by each semaphore's own size, not the caller's: idle one-permit agents
    /// are pruned when a two-permit person looks theirs up.
    #[test]
    fn idle_semaphores_of_another_size_are_pruned() {
        let permits = ActorPermits::default();
        for n in 0..=PRUNE_ABOVE {
            let _ = permits.get(&format!("agent:{n}"), 1);
        }
        let _ = permits.get("human:1", 2);
        let len = permits.actors.lock().unwrap().len();
        assert_eq!(len, 1);
    }
}
