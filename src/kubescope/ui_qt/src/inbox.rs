//! How work from other threads and what the person does meet the window.
//!
//! Qt widgets belong to the thread that made them. Other threads (the ones that ask the
//! cluster) `post` a task, which runs later on the window's thread, and what the person
//! does comes back through the handler set with `on_event`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Mutex;

use crate::MainWindow;

type Task = Box<dyn FnOnce(&MainWindow) + Send>;
type Handler = Box<dyn FnMut(&MainWindow, &str, &str)>;

static INBOX: Mutex<VecDeque<Task>> = Mutex::new(VecDeque::new());

thread_local! {
    static WINDOW: RefCell<Option<Rc<MainWindow>>> = const { RefCell::new(None) };
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// Makes `window` the one the posted tasks run on; call it on the thread that made it.
pub fn install(window: &Rc<MainWindow>) {
    WINDOW.with(|slot| *slot.borrow_mut() = Some(Rc::clone(window)));
}

/// Sets what happens when the person does something the window watches: the handler gets
/// the window, the kind (`refresh`, `context`) and the argument.
pub fn on_event(handler: impl FnMut(&MainWindow, &str, &str) + 'static) {
    HANDLER.with(|slot| *slot.borrow_mut() = Some(Box::new(handler)));
}

/// Runs a task on the thread of the window, soon. Any thread may call it.
pub fn post(task: impl FnOnce(&MainWindow) + Send + 'static) {
    INBOX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push_back(Box::new(task));
    crate::wake();
}

/// Runs every task that was posted; called by the window's thread.
pub(crate) fn drain() {
    let Some(window) = WINDOW.with(|slot| slot.borrow().clone()) else {
        return;
    };
    loop {
        let task = INBOX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front();
        match task {
            Some(task) => task(&window),
            None => break,
        }
    }
}

/// Passes what the person did to the handler.
pub(crate) fn event(kind: &str, argument: &str) {
    let Some(window) = WINDOW.with(|slot| slot.borrow().clone()) else {
        return;
    };
    // the handler is taken out while it runs, so it may set another one
    let taken = HANDLER.with(|slot| slot.borrow_mut().take());
    if let Some(mut handler) = taken {
        handler(&window, kind, argument);
        HANDLER.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.is_none() {
                *slot = Some(handler);
            }
        });
    }
}
