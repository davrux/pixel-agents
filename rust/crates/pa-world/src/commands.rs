//! The slash-command registry — `shared/src/commands.ts`, shared by the server (which runs and
//! gates them, `mayRunCommand`) and the client (`/help`, completion). A new destination or
//! chat-triggerable feature gets a command here in the same change; it then shows up in `/help`.

/// The WebSocket close code a kicked client sees (`KICK_CLOSE_CODE`).
pub const KICK_CLOSE_CODE: u16 = 4100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandGroup {
    User,
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub group: CommandGroup,
    pub usage: &'static str,
    pub summary: &'static str,
}

const fn c(name: &'static str, group: CommandGroup, usage: &'static str, summary: &'static str) -> CommandSpec {
    CommandSpec {
        name,
        group,
        usage,
        summary,
    }
}

use CommandGroup::{Admin, User};

pub const COMMANDS: &[CommandSpec] = &[
    c(
        "help",
        User,
        "/help [command]",
        "List available commands, or show help for one command.",
    ),
    c(
        "race",
        User,
        "/race [easy|medium|hard|stop]",
        "Start a race for everyone in a kart, on a track. Without one, drive around as long as you like.",
    ),
    c(
        "season",
        User,
        "/season",
        "Show this track’s standings and the championship across every track.",
    ),
    c(
        "afk",
        User,
        "/afk",
        "Toggle an \"afk\" marker over your avatar; it clears when you move or run /afk again.",
    ),
    c(
        "users",
        User,
        "/users [all|online]",
        "List users in your zone (★ = admin); /users all = every account (with zone/offline); /users online = everyone online.",
    ),
    c(
        "add",
        Admin,
        "/add <loginid> <password>",
        "Create a user account (password min 6 characters).",
    ),
    c(
        "delete",
        Admin,
        "/delete <loginid>",
        "Delete a user account and its avatar/prefs.",
    ),
    c(
        "set-admin",
        Admin,
        "/set-admin <loginid>",
        "Grant a user global admin rights.",
    ),
    c(
        "remove-admin",
        Admin,
        "/remove-admin <loginid>",
        "Revoke a user's global admin rights.",
    ),
    c(
        "kick",
        Admin,
        "/kick <loginid>",
        "Disconnect an online user (they can log back in).",
    ),
    c(
        "admin-site",
        Admin,
        "/admin-site",
        "Open the administration page (users, roles, room passwords).",
    ),
    c(
        "matrix",
        User,
        "/matrix [@user:server]",
        "Open the Matrix chat panel (optionally start a direct chat).",
    ),
    c(
        "reload",
        User,
        "/reload",
        "Reload the app, exactly like the browser's reload — also works in the desktop app.",
    ),
];

/// `findCommand`: by name, with or without the slash, case-insensitively.
pub fn find_command(name: &str) -> Option<&'static CommandSpec> {
    let n = name.trim().trim_start_matches('/').trim().to_lowercase();
    COMMANDS.iter().find(|c| c.name == n)
}

/// `commandsForGroup`: what `/help` lists for this viewer.
pub fn commands_for_group(is_admin: bool) -> impl Iterator<Item = &'static CommandSpec> {
    COMMANDS.iter().filter(move |c| is_admin || c.group == User)
}

/// `mayRunCommand`: the gate (server-side; the client only uses it to hide entries).
pub fn may_run_command(cmd: &CommandSpec, is_admin: bool) -> bool {
    cmd.group == User || is_admin
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_and_gate() {
        assert_eq!(find_command("/Help").map(|c| c.name), Some("help"));
        let kick = find_command("kick").unwrap();
        assert!(!may_run_command(kick, false));
        assert!(may_run_command(kick, true));
        assert!(commands_for_group(false).all(|c| c.group == User));
    }
}
