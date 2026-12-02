//! Three small pieces of the Matrix glue that have no state of their own: the threads list
//! (MATRIX-82), the typing preference (MATRIX-54, 93) and what `Start fresh` leaves behind
//! (MATRIX-19). The host in `matrix_host.rs` calls them; they hold no session, so each is testable
//! on its own.

use std::sync::Arc;

use pa_matrix_model::{RoomVm, ThreadInfoVm, ThreadsVm};
use pa_matrix_session::MatrixClient;
use pa_matrix_session::storage::DevicePrefs;

/// What the threads list of a room came to (`MatrixStore.threads()` after `threadsReady`).
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadsOutcome {
    /// Every thread the room knows, unread first, then newest.
    pub list: Vec<ThreadInfoVm>,
    /// The words of a failed fetch (`Couldn't load older threads — <error>` is the view's); empty
    /// when it worked.
    pub error: String,
}

/// Asks the homeserver for the room's threads, once per room per run (the model remembers), and
/// merges them with what the loaded events show. A failed fetch still returns the threads the
/// loaded events show, with the error beside them: the list is useful without the server's half.
pub async fn load_threads(vm: &ThreadsVm, client: &MatrixClient, room_id: &str) -> ThreadsOutcome {
    let error = match vm.load(room_id).await {
        Ok(()) => String::new(),
        Err(e) => e.0,
    };
    let room = match room_id.try_into() {
        Ok(id) => client.sdk().get_room(id),
        Err(_) => None,
    };
    let list = match room {
        Some(r) => vm.threads(&r).await,
        None => Vec::new(),
    };
    ThreadsOutcome { list, error }
}

/// Where the preference `Let others see when I'm typing` has to reach: the open room's model,
/// which is what sends the notices (MATRIX-93).
pub trait TypingSink {
    /// Whether a typing notice may be sent.
    fn set_send_typing(&self, on: bool);
}

impl TypingSink for RoomVm {
    fn set_send_typing(&self, on: bool) {
        RoomVm::set_send_typing(self, on);
    }
}

impl<T: TypingSink + ?Sized> TypingSink for Arc<T> {
    fn set_send_typing(&self, on: bool) {
        (**self).set_send_typing(on);
    }
}

/// Hands the stored preference to a room model. The model's own default is "on", so without this
/// a person who turned it off kept sending notices (MATRIX-54).
pub fn apply_typing_pref(sink: Option<&impl TypingSink>, prefs: &DevicePrefs) {
    if let Some(s) = sink {
        s.set_send_typing(prefs.send_typing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    /// 0 = never told, 1 = off, 2 = on.
    #[derive(Default)]
    struct Fake(AtomicU8);
    impl TypingSink for Fake {
        fn set_send_typing(&self, on: bool) {
            self.0.store(if on { 2 } else { 1 }, Ordering::SeqCst);
        }
    }

    #[test]
    fn matrix_54_the_stored_typing_preference_reaches_the_room_model() {
        let off = DevicePrefs {
            send_typing: false,
            ..DevicePrefs::default()
        };
        let vm = Arc::new(Fake::default());
        apply_typing_pref(Some(&vm), &off);
        assert_eq!(vm.0.load(Ordering::SeqCst), 1, "off is passed on");
        apply_typing_pref(Some(&vm), &DevicePrefs::default());
        assert_eq!(vm.0.load(Ordering::SeqCst), 2, "and on again");
        // No room open: nothing to tell, nothing breaks.
        apply_typing_pref(None::<&Fake>, &off);
    }
}
