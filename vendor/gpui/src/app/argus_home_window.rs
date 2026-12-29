//! Argus patch: an entity can stay with one window, whichever windows draw it.
//! `App::with_window`, and with it `WeakEntity::update_in`, goes to the
//! window that drew the entity last. A second window that shows the state of
//! the main one would take the main one's tasks over, and end them as it
//! closes.
use super::App;
use crate::{EntityId, WindowId};

impl App {
    /// Route updates to this window only. After it closes, calls through
    /// `with_window` return None until the owner explicitly binds a new home.
    pub fn keep_in_window(&mut self, entity: EntityId, window: WindowId) {
        let home = self.windows.contains_key(window).then_some(window);
        self.home_window_by_entity.insert(entity, home);
    }

    pub(super) fn home_window_closed(&mut self, window: WindowId) {
        // Keep the pin until entity release. Removing the entry would hand
        // the entity's tasks to the last secondary window that drew it.
        for home in self.home_window_by_entity.values_mut() {
            if *home == Some(window) {
                *home = None;
            }
        }
    }

    /// Only an unpinned entity follows the window that drew it last.
    pub(super) fn window_of(&self, entity: EntityId) -> Option<WindowId> {
        self.home_window_by_entity
            .get(&entity)
            .copied()
            .unwrap_or_else(|| self.current_window_by_entity.get(&entity).copied())
    }
}
