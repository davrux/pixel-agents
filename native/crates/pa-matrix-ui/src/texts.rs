//! Every fixed string of the panel shell, quoted from matrix.md (typographic apostrophes and
//! ellipses included) and MatrixUI.ts. Server and user text never passes through here.

/// The window title.
pub const WINDOW_TITLE: &str = "Matrix";
/// The `✉` bar button while an identity exists.
pub const BAR_BUTTON_TITLE: &str = "Matrix chat";
/// The `✉` bar button before the identity arrived (disabled).
pub const BAR_BUTTON_CONNECTING: &str = "Connecting\u{2026}";
/// `/matrix` before the identity (MATRIX-05).
pub const CMD_STILL_CONNECTING: &str = "Still connecting \u{2014} try again in a moment.";
/// `/matrix` with a bad argument.
pub const CMD_USAGE: &str = "Usage: /matrix [@user:server]";
/// The `/matrix` system line when the panel cannot be created (MATRIX-03, native wording).
pub const COULD_NOT_LOAD: &str = "Could not load Matrix chat \u{2014} try restarting.";

/// The filter field's placeholder (MATRIX-39).
pub const FILTER_PLACEHOLDER: &str = "Filter rooms\u{2026}";
/// The accessible name of the filter field.
pub const FILTER_NAME: &str = "Filter rooms";
/// `✚ New chat`.
pub const NEW_CHAT: &str = "\u{271a} New chat";
/// `⊞ New group`.
pub const NEW_GROUP: &str = "\u{229e} New group";
/// `⇥ Join room`.
pub const JOIN_ROOM: &str = "\u{21e5} Join room";
/// `✓ Read all`: the room list's "mark every room read" button (MATRIX-104).
pub const READ_ALL: &str = "\u{2713} Read all";
/// While it runs.
pub const READ_ALL_BUSY: &str = "Marking\u{2026}";
/// Its tooltip and accessible name.
pub const READ_ALL_NAME: &str = "Mark all messages as read";
/// One room refused.
pub const READ_ALL_ONE_FAILED: &str = "One room could not be marked as read.";
/// `N rooms could not be marked as read.`
pub fn read_all_failed(n: u32) -> String {
    if n == 1 {
        READ_ALL_ONE_FAILED.to_owned()
    } else {
        format!("{n} rooms could not be marked as read.")
    }
}
/// An empty tab.
pub const NO_ROOMS_YET: &str = "No rooms yet.";
/// `Invitation` (one).
pub const INVITATION: &str = "Invitation";
/// `Accept`.
pub const ACCEPT: &str = "Accept";
/// `Decline`.
pub const DECLINE: &str = "Decline";
/// `Wants to chat with you`.
pub const WANTS_TO_CHAT: &str = "Wants to chat with you";
/// `You were invited`.
pub const YOU_WERE_INVITED: &str = "You were invited";

/// `Back to chats`: the name and tooltip of every back button of the encryption and
/// notification views.
pub const BACK_TO_CHATS: &str = "Back to chats";
/// The `◀` of a room header: back to the list.
pub const BACK_TO_CHATS_ROOM: &str = "Back";
/// The room avatar button of the header.
pub const ROOM_PICTURE: &str = "View this chat's picture";
/// The thread tag of the header: tooltip.
pub const THREAD_TAG_TITLE: &str = "You are in a thread";
/// The thread tag of the header: accessible name.
pub const THREAD_TAG_NAME: &str = "Thread";
/// The threads button.
pub const THREADS_TITLE: &str = "Threads in this chat";
/// The media button: tooltip.
pub const MEDIA_TITLE: &str = "Pictures & files shared in this chat";
/// The media button: accessible name.
pub const MEDIA_NAME: &str = "Pictures and files shared in this chat";
/// The info button.
pub const INFO_TITLE: &str = "About this chat";
/// The rail landmark.
pub const RAIL_NAME: &str = "Recent chats";

/// The 🔔 view title.
pub const NOTIFICATIONS_VIEW_TITLE: &str = "Notifications";
/// `Notify me about new messages`.
pub const PREF_NOTIFY: &str = "Notify me about new messages";
/// Its hint.
pub const PREF_NOTIFY_HINT: &str = "Mentions and direct messages always notify. Other rooms only notify while this window is closed or the app is in the background \u{2014} never for the room you are reading. Muted rooms stay muted: your homeserver\u{2019}s notification rules are what decide, so anything you have silenced in another client is silent here too.";
/// `Show the message text`.
pub const PREF_BODY: &str = "Show the message text";
/// Its hint.
pub const PREF_BODY_HINT: &str = "Off by default. A notification is handed to your desktop\u{2019}s notification service, which may keep it in a log or show it on a lock screen \u{2014} so for an encrypted room this puts decrypted text somewhere outside the app. Left off, notifications say only who wrote and where.";
/// `Let others see when I'm typing`.
pub const PREF_TYPING: &str = "Let others see when I\u{2019}m typing";
/// Its hint.
pub const PREF_TYPING_HINT: &str = "Shows a \u{201c}\u{2026}is typing\u{201d} line to the people in the room while you write, the way you see theirs. Off, you still see everyone else\u{2019}s \u{2014} this only stops yours. A per-device choice, like the rest of this page.";

/// The members view: loading line.
pub const LOADING_MEMBERS: &str = "Loading members\u{2026}";
/// `Retry` link.
pub const RETRY: &str = "Retry";
/// `INVITE` label.
pub const INVITE_LABEL: &str = "INVITE";
/// The invite field's placeholder.
pub const INVITE_PLACEHOLDER: &str = "@user:server";
/// The invite field's accessible name.
pub const INVITE_NAME: &str = "Invite by address";
/// The invite button.
pub const INVITE: &str = "Invite";
/// A bad address.
pub const BAD_MXID: &str = "Enter an address like @user:server.";
/// `Leave room`.
pub const LEAVE_ROOM: &str = "Leave room";
/// `invited` (the dimmed member row).
pub const INVITED: &str = "invited";

/// The media overview: nothing loaded.
pub const MEDIA_EMPTY: &str = "No pictures or files in the loaded messages yet.";
/// `Load older messages`.
pub const LOAD_OLDER: &str = "Load older messages";
/// `Loading…`.
pub const LOADING: &str = "Loading\u{2026}";
/// The footer once the whole conversation is loaded.
pub const MEDIA_COMPLETE: &str = "That covers this whole conversation.";
/// The footer otherwise.
pub const MEDIA_PARTIAL: &str =
    "Showing what this session has loaded \u{2014} older messages may hold more.";

/// The info view's title.
pub const INFO_VIEW_TITLE: &str = "\u{2139}\u{fe0f} About this chat";
/// `DESCRIPTION`.
pub const DESCRIPTION: &str = "DESCRIPTION";
/// `PRIVACY`.
pub const PRIVACY: &str = "PRIVACY";
/// No topic, a direct message.
pub const NO_TOPIC_DM: &str = "No description \u{2014} a direct message rarely has one.";
/// No topic, a group.
pub const NO_TOPIC: &str = "No description set.";
/// The room is not loaded.
pub const INFO_UNKNOWN_ROOM: &str =
    "This chat isn't loaded on this device, so its settings can't be shown.";
/// The note under a defaulted history visibility.
pub const HISTORY_DEFAULTED: &str = "This chat never set this, so it is Matrix's default.";
/// The note under an encrypted room whose history is not `joined`.
pub const HISTORY_NEEDS_KEYS: &str = "Because this chat is encrypted, reading older messages also needs the keys for them \u{2014} a new member may still see \"unable to decrypt\" instead.";

/// New chat: the search field.
pub const DM_SEARCH_PLACEHOLDER: &str = "Search people or paste @user:server";
/// New chat: nothing typed.
pub const DM_HINT: &str = "Search by name or paste an @user:server address.";
/// New chat: a request is out.
pub const DM_SEARCHING: &str = "Searching\u{2026}";
/// New chat: no rows.
pub const DM_NO_MATCHES: &str = "No matches.";
/// The `Chat` button.
pub const CHAT: &str = "Chat";
/// While the DM is being created.
pub const STARTING: &str = "Starting\u{2026}";
/// New group: the name error.
pub const NAME_REQUIRED: &str = "Name is required.";
/// New group: the hint.
pub const GROUP_HINT: &str =
    "Private rooms are invite-only. Public rooms can be found and joined by anyone.";
/// `Address (optional)`.
pub const ADDRESS_OPTIONAL: &str = "Address (optional)";
/// `Create`.
pub const CREATE: &str = "Create";
/// Join: the field's placeholder.
pub const JOIN_PLACEHOLDER: &str = "#room:server (or !roomid:server via.example.org)";
/// Join: the hint.
pub const JOIN_HINT: &str = "An address like #room:server is enough. A raw room id also needs the server to route through, separated by a space.";
/// Join: `Join`.
pub const JOIN: &str = "Join";
/// Join: the input is neither an alias nor a room id.
pub const JOIN_BAD_INPUT: &str = "Enter an address like #room:server.";
/// Join: `M_FORBIDDEN`.
pub const JOIN_FORBIDDEN: &str = "You are not invited to that room, and it is not public.";
/// Join: `M_NOT_FOUND`.
pub const JOIN_NOT_FOUND: &str = "No such room \u{2014} a room id usually also needs the server to join through, e.g. !abc:example.org matrix.org.";

/// The user card: `Message`.
pub const CARD_MESSAGE: &str = "\u{1f4ac} Message";
/// The user card: `Mention`.
pub const CARD_MENTION: &str = "@ Mention";
/// The user card: `Copy user ID`.
pub const CARD_COPY: &str = "\u{29c9} Copy user ID";
/// Toast after a copy.
pub const COPIED: &str = "Copied to clipboard.";
/// Toast when the clipboard failed without a reason.
pub const COULDNT_COPY: &str = "Couldn't copy.";
/// Toast after the profile picture was set.
pub const PROFILE_UPDATED: &str = "Profile picture updated.";
/// The room picture could not be shown.
pub const NOT_DISPLAYABLE: &str = "Not a displayable picture.";

/// The accessible name of the 🔒 of an encrypted room.
pub fn lock_title(warn: bool) -> &'static str {
    if warn {
        pa_matrix_session::texts::E2EE_TITLE_WARN
    } else {
        pa_matrix_session::texts::E2EE_TITLE
    }
}

/// `Leave <name>?`.
pub fn leave_title(name: &str) -> String {
    format!("Leave {name}?")
}

/// `No rooms match "<term>".`
pub fn no_rooms_match(term: &str) -> String {
    format!("No rooms match \"{term}\".")
}

/// `Invitations (<n>)` or `Invitation`.
pub fn invitations_label(n: usize) -> String {
    if n == 1 {
        INVITATION.to_owned()
    } else {
        format!("Invitations ({n})")
    }
}

/// `<n> unread`.
pub fn unread_name(n: u32) -> String {
    format!("{n} unread")
}

/// `<n> invitation(s) — show`.
pub fn invitations_show(n: usize) -> String {
    if n == 1 {
        "1 invitation \u{2014} show".to_owned()
    } else {
        format!("{n} invitations \u{2014} show")
    }
}

/// `Threads in this chat` / `Threads in this chat — <n> unread`.
pub fn threads_title(unread: u32) -> String {
    if unread > 0 {
        format!("{THREADS_TITLE} \u{2014} {unread} unread")
    } else {
        THREADS_TITLE.to_owned()
    }
}

/// `Thread in <room>`.
pub fn thread_in(room: &str) -> String {
    format!("Thread in {room}")
}

/// The member line under the room name (MATRIX-86).
pub fn member_line(is_dm: bool, joined: u32, invited: u32) -> String {
    if is_dm {
        return "Direct message".to_owned();
    }
    let members = if joined == 1 {
        "1 member".to_owned()
    } else {
        format!("{joined} members")
    };
    if invited > 0 {
        format!("{members}, {invited} invited")
    } else {
        members
    }
}

/// `Start a chat with <mxid>`.
pub fn start_chat_with(mxid: &str) -> String {
    format!("Start a chat with {mxid}")
}

/// `MEMBERS (<n>)`.
pub fn members_label(n: usize) -> String {
    format!("MEMBERS ({n})")
}

/// `INVITED (<n>)`.
pub fn invited_label(n: usize) -> String {
    format!("INVITED ({n})")
}

/// `PICTURES (<n>)`.
pub fn pictures_label(n: usize) -> String {
    format!("PICTURES ({n})")
}

/// `FILES (<n>)`.
pub fn files_label(n: usize) -> String {
    format!("FILES ({n})")
}

/// The badge of the host's `✉` button: `99+` above 99, `None` at 0.
pub fn bar_badge(n: u32) -> Option<String> {
    match n {
        0 => None,
        1..=99 => Some(n.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// The tray tooltip (MATRIX-04).
pub fn tray_tooltip(n: u32) -> String {
    match n {
        0 => "Pixel Agents".to_owned(),
        1 => "Pixel Agents \u{2014} 1 new message".to_owned(),
        _ => format!("Pixel Agents \u{2014} {n} new messages"),
    }
}
