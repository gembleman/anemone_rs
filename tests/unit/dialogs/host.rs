use std::cell::Cell;
use std::rc::Rc;

use super::*;

struct Probe {
    destroyed: Rc<Cell<u32>>,
}

impl HostedDialog for Probe {
    type Init = ();
    const RESOURCE_ID: u16 = 0;

    fn create(_hwnd: HWND, _init: Self::Init) -> Result<Self> {
        Ok(Self {
            destroyed: Rc::default(),
        })
    }

    fn handle_message(&mut self, _msg: u32, _wparam: WPARAM, _lparam: LPARAM) -> DialogResult {
        DialogResult::Unhandled
    }

    fn destroy(&mut self) {
        self.destroyed.set(self.destroyed.get() + 1);
    }
}

fn probe() -> (Rc<StateCell<Probe>>, Rc<Cell<u32>>) {
    let destroyed = Rc::new(Cell::new(0));
    let cell = Rc::new(StateCell::new(Probe {
        destroyed: destroyed.clone(),
    }));
    (cell, destroyed)
}

#[test]
fn destroy_during_a_borrow_runs_once_after_the_borrow_ends() {
    let (window_reference, destroyed) = probe();
    let dispatch_reference = window_reference.clone();

    dispatch_reference.with_mut(|_state| {
        window_reference.window_destroyed();
        assert_eq!(destroyed.get(), 0);
    });
    drop(window_reference);
    assert_eq!(destroyed.get(), 1);

    dispatch_reference.with_mut(|_state| {});
    assert_eq!(destroyed.get(), 1);
}

#[test]
fn destroy_without_a_borrow_runs_immediately() {
    let (cell, destroyed) = probe();
    cell.window_destroyed();
    assert_eq!(destroyed.get(), 1);
}
