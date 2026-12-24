use std::{
    cell::{Cell, Ref, RefCell},
    rc::Rc,
};

use crate::{config::Config, dialogs::models::SettingsDraft};

pub(crate) struct ConfigState {
    committed: Rc<RefCell<Config>>,
    editing: Option<EditSession>,
    live_session: Rc<Cell<u64>>,
    last_session: u64,
}

struct EditSession {
    id: u64,
    draft: Rc<RefCell<SettingsDraft>>,
}

#[derive(Clone)]
pub(crate) struct SettingsSession {
    id: u64,
    draft: Rc<RefCell<SettingsDraft>>,
    committed: Rc<RefCell<Config>>,
    live_session: Rc<Cell<u64>>,
}

impl ConfigState {
    pub(crate) fn new(config: Config) -> Self {
        Self {
            committed: Rc::new(RefCell::new(config)),
            editing: None,
            live_session: Rc::new(Cell::new(0)),
            last_session: 0,
        }
    }

    pub(crate) fn effective(&self) -> Ref<'_, Config> {
        match &self.editing {
            Some(session) => Ref::map(session.draft.borrow(), |draft| &**draft),
            None => self.committed.borrow(),
        }
    }

    pub(crate) fn committed(&self) -> Ref<'_, Config> {
        self.committed.borrow()
    }

    pub(crate) fn change<T: Clone>(
        &mut self,
        compute: impl FnOnce(&Config) -> T,
        write: impl Fn(&mut Config, T),
    ) -> T {
        let value = compute(&self.effective());
        write(&mut self.committed.borrow_mut(), value.clone());
        if let Some(session) = &self.editing {
            write(&mut session.draft.borrow_mut(), value.clone());
        }
        value
    }

    pub(crate) fn reconcile(
        &mut self,
        field: fn(&mut Config) -> &mut bool,
        requested: bool,
        actual: bool,
    ) -> bool {
        if requested == actual {
            return false;
        }
        if let Some(session) = &self.editing {
            let mut draft = session.draft.borrow_mut();
            let value = field(&mut draft);
            if *value == requested {
                *value = actual;
            }
        }
        let mut committed = self.committed.borrow_mut();
        let value = field(&mut committed);
        let committed_changed = *value == requested;
        if committed_changed {
            *value = actual;
        }
        committed_changed
    }

    pub(crate) fn begin_session(&mut self) -> SettingsSession {
        self.last_session += 1;
        let id = self.last_session;
        let draft = Rc::new(RefCell::new(SettingsDraft::new(
            self.committed.borrow().clone(),
        )));
        self.editing = Some(EditSession { id, draft });
        self.live_session.set(id);
        self.session_handle(self.editing.as_ref().expect("session was just created"))
    }

    pub(crate) fn current_session(&self) -> Option<SettingsSession> {
        self.editing
            .as_ref()
            .map(|session| self.session_handle(session))
    }

    pub(crate) fn is_current(&self, id: u64) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|session| session.id == id)
    }

    pub(crate) fn end_session(&mut self, id: u64) -> bool {
        if !self.is_current(id) {
            return false;
        }
        self.editing = None;
        self.live_session.set(0);
        true
    }

    fn session_handle(&self, session: &EditSession) -> SettingsSession {
        SettingsSession {
            id: session.id,
            draft: Rc::clone(&session.draft),
            committed: Rc::clone(&self.committed),
            live_session: Rc::clone(&self.live_session),
        }
    }
}

impl SettingsSession {
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn draft(&self) -> Rc<RefCell<SettingsDraft>> {
        Rc::clone(&self.draft)
    }

    pub(crate) fn apply(&self) -> bool {
        if self.live_session.get() != self.id {
            return false;
        }
        let applied = self.draft.borrow().clone().into_config();
        *self.committed.borrow_mut() = applied;
        true
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/config_state.rs"]
mod tests;
