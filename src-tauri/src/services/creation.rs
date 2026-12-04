//! Serialize service creation by ID and invalidate work when its view is closed.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};
use tauri::async_runtime;

#[derive(Default)]
pub(crate) struct ServiceCreations(Mutex<HashMap<String, Weak<CreationSlot>>>);

#[derive(Default)]
struct CreationSlot {
    queue: async_runtime::Mutex<()>,
    generation: Mutex<u64>,
}

#[derive(Clone)]
pub(super) struct Creation {
    slot: Arc<CreationSlot>,
    generation: u64,
}

impl ServiceCreations {
    pub(super) fn begin(&self, id: &str) -> Creation {
        let mut slots = self.0.lock().unwrap();
        let slot = slots.get(id).and_then(Weak::upgrade).unwrap_or_else(|| {
            let slot = Arc::new(CreationSlot::default());
            slots.insert(id.to_owned(), Arc::downgrade(&slot));
            slot
        });
        let generation = *slot.generation.lock().unwrap();
        Creation { slot, generation }
    }

    pub(super) fn cancel(&self, ids: &[String]) {
        let mut slots = self.0.lock().unwrap();
        for id in ids {
            if let Some(slot) = slots.get(id).and_then(Weak::upgrade) {
                slot.cancel();
            } else {
                slots.remove(id);
            }
        }
    }

    pub(super) fn cancel_all(&self) {
        self.0.lock().unwrap().retain(|_, slot| {
            if let Some(slot) = slot.upgrade() {
                slot.cancel();
                true
            } else {
                false
            }
        });
    }
}

impl CreationSlot {
    fn cancel(&self) {
        let mut generation = self.generation.lock().unwrap();
        *generation = generation.wrapping_add(1);
    }
}

impl Creation {
    pub(super) async fn wait_turn(&self) -> impl Send + '_ {
        self.slot.queue.lock().await
    }

    #[cfg(windows)]
    pub(super) fn try_turn(&self) -> Option<impl Drop + '_> {
        self.slot.queue.try_lock().ok()
    }

    pub(super) fn is_current(&self) -> bool {
        *self.slot.generation.lock().unwrap() == self.generation
    }

    // Commit the registry changes together with the final generation check.
    // No native window operations run while holding this lock.
    pub(super) fn commit(&self, register: impl FnOnce()) -> bool {
        let generation = self.slot.generation.lock().unwrap();
        if *generation != self.generation {
            return false;
        }
        register();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_view_invalidates_old_work_without_unlocking_a_replacement() {
        tauri::async_runtime::block_on(async {
            let queue = ServiceCreations::default();
            let pending = queue.begin("mail");
            let running = pending.wait_turn().await;
            let queued = queue.begin("mail");
            queue.cancel(&["mail".into()]);
            let replacement = queue.begin("mail");
            assert!(!pending.is_current());
            assert!(!queued.commit(|| panic!("cancelled work cannot register")));
            assert!(replacement.is_current());
            assert!(replacement.slot.queue.try_lock().is_err());
            drop(running);
            let _replacement_turn = replacement.wait_turn().await;
            assert!(replacement.commit(|| {}));
            queue.cancel_all();
            assert!(!replacement.is_current());
        });
    }
}
