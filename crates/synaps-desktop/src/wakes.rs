//! Tests: what told a view pane (or the app) to draw, and each draw, in
//! the order they came, on the test's thread (Shady #153 R2 P3-02). A
//! count of pane draws one over says what drew the extra one: the notes
//! between the draws it counts. Kept only on a test's thread that asked
//! ([`start`]): every other test's window allocates nothing for it (a
//! test that holds the window's memory steady would see it grow).
//! Production builds have none of it.

use std::cell::{Cell, RefCell};

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The notes kept: a long test drops its oldest half at a time.
const KEEP: usize = 4096;

/// Notes kept from here on this thread, none before.
pub(crate) fn start() {
    ON.with(|on| on.set(true));
    take();
}

/// A note, formatted only when this thread keeps them.
pub(crate) fn note(what: impl FnOnce() -> String) {
    if !ON.with(Cell::get) {
        return;
    }
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        if l.len() >= KEEP {
            l.drain(..KEEP / 2);
        }
        l.push(what());
    });
}

/// The notes since the last take.
pub(crate) fn take() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn notes_come_back_in_order_and_once() {
        super::start();
        super::note(|| "before".into());
        super::start();
        super::note(|| "a".into());
        super::note(|| "b".into());
        assert_eq!(super::take(), ["a", "b"]);
        assert!(super::take().is_empty());
    }

    #[test]
    fn a_thread_that_never_asked_keeps_none() {
        let kept = std::thread::spawn(|| {
            super::note(|| "a".into());
            super::take()
        });
        assert!(kept.join().expect("the thread").is_empty());
    }

    #[test]
    fn a_long_log_keeps_its_newest() {
        super::start();
        for i in 0..super::KEEP + 10 {
            super::note(|| i.to_string());
        }
        let l = super::take();
        assert!(l.len() <= super::KEEP, "{}", l.len());
        assert_eq!(l.last().map(String::as_str), Some((super::KEEP + 9).to_string().as_str()));
    }
}
