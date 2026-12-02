//! The mailbox between the tokio workers and the main thread (ARCHITECTURE 4.1: "EventLoopProxy
//! wake (coalesced)").
//!
//! Everything that happens off the main thread (a session event, a fetch that landed, an updater
//! answer) is put here; the main thread drains it when it wakes. The wake itself is coalesced: only
//! the post that finds the mailbox empty calls the waker, so a burst of twenty patches is one
//! `EventLoopProxy::send_event`, not twenty. The waker is a closure so the winit loop, the headless
//! smoke loop and the tests each bring their own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Wakes the thread that drains a [`Mailbox`].
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// The sending half, cloned into every task.
pub struct Outbox<T> {
    tx: Sender<T>,
    armed: Arc<AtomicBool>,
    waker: Waker,
}

impl<T> Clone for Outbox<T> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            armed: self.armed.clone(),
            waker: self.waker.clone(),
        }
    }
}

impl<T> Outbox<T> {
    /// Posts a value. The waker runs only when the mailbox was empty (nobody has been told yet).
    pub fn post(&self, v: T) {
        if self.tx.send(v).is_ok() && !self.armed.swap(true, Ordering::AcqRel) {
            (self.waker)();
        }
    }
}

/// The receiving half, owned by the main thread.
pub struct Mailbox<T> {
    rx: Mutex<Receiver<T>>,
    armed: Arc<AtomicBool>,
}

impl<T> Mailbox<T> {
    /// A mailbox and its first outbox.
    pub fn new(waker: Waker) -> (Mailbox<T>, Outbox<T>) {
        let (tx, rx) = channel();
        let armed = Arc::new(AtomicBool::new(false));
        (
            Mailbox {
                rx: Mutex::new(rx),
                armed: armed.clone(),
            },
            Outbox { tx, armed, waker },
        )
    }

    /// Takes everything that has arrived. The flag is cleared BEFORE draining, so a post that races
    /// the drain either lands in this batch or wakes the next one: no post is left unannounced.
    pub fn drain(&self) -> Vec<T> {
        self.armed.store(false, Ordering::Release);
        let rx = self
            .rx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rx.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn a_burst_is_one_wake_and_nothing_is_lost() {
        let wakes = Arc::new(AtomicU32::new(0));
        let w = wakes.clone();
        let (mb, out) = Mailbox::<u32>::new(Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        }));
        for i in 0..20 {
            out.post(i);
        }
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        assert_eq!(mb.drain(), (0..20).collect::<Vec<_>>());
        out.post(99);
        assert_eq!(
            wakes.load(Ordering::SeqCst),
            2,
            "a drained mailbox wakes again"
        );
        assert_eq!(mb.drain(), vec![99]);
        assert!(mb.drain().is_empty());
    }

    #[test]
    fn posts_from_many_threads_all_arrive() {
        let (mb, out) = Mailbox::<u32>::new(Arc::new(|| {}));
        let hs: Vec<_> = (0..8)
            .map(|t| {
                let o = out.clone();
                std::thread::spawn(move || {
                    for i in 0..100 {
                        o.post(t * 100 + i);
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let mut got = mb.drain();
        got.sort_unstable();
        assert_eq!(got, (0..800).collect::<Vec<_>>());
    }
}
