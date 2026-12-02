//! The slash-command registry and the chat-line routing around it (SHAREDLOGIC-04, WIRE-24).
//! TS: `shared/src/commands.ts`, `client/src/ui/chatUI.ts:211-273`, `OfficeScene.ts:5645-5677`.

use crate::js;

/// Which viewers may run a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandGroup {
    /// Every signed-in viewer.
    User,
    /// Global admins only.
    Admin,
}

/// One registry row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandDef {
    /// Name without the slash, lower case.
    pub name: &'static str,
    /// Who may run it.
    pub group: CommandGroup,
    /// Usage line shown in `/help`.
    pub usage: &'static str,
    /// One-line summary.
    pub summary: &'static str,
}

/// `COMMANDS`, in TS order (the `/help` order).
pub const COMMANDS: &[CommandDef] = &[
    CommandDef {
        name: "help",
        group: CommandGroup::User,
        usage: "/help [command]",
        summary: "List available commands, or show help for one command.",
    },
    CommandDef {
        name: "race",
        group: CommandGroup::User,
        usage: "/race [easy|medium|hard|stop]",
        summary: "Start a race for everyone in a kart, on a track. Without one, drive around as long as you like.",
    },
    CommandDef {
        name: "season",
        group: CommandGroup::User,
        usage: "/season",
        summary: "Show this track\u{2019}s standings and the championship across every track.",
    },
    CommandDef {
        name: "afk",
        group: CommandGroup::User,
        usage: "/afk",
        summary: "Toggle an \"afk\" marker over your avatar; it clears when you move or run /afk again.",
    },
    CommandDef {
        name: "users",
        group: CommandGroup::User,
        usage: "/users [all|online]",
        summary: "List users in your zone (\u{2605} = admin); /users all = every account (with zone/offline); /users online = everyone online.",
    },
    CommandDef {
        name: "add",
        group: CommandGroup::Admin,
        usage: "/add <loginid> <password>",
        summary: "Create a user account (password min 6 characters).",
    },
    CommandDef {
        name: "delete",
        group: CommandGroup::Admin,
        usage: "/delete <loginid>",
        summary: "Delete a user account and its avatar/prefs.",
    },
    CommandDef {
        name: "set-admin",
        group: CommandGroup::Admin,
        usage: "/set-admin <loginid>",
        summary: "Grant a user global admin rights.",
    },
    CommandDef {
        name: "remove-admin",
        group: CommandGroup::Admin,
        usage: "/remove-admin <loginid>",
        summary: "Revoke a user's global admin rights.",
    },
    CommandDef {
        name: "kick",
        group: CommandGroup::Admin,
        usage: "/kick <loginid>",
        summary: "Disconnect an online user (they can log back in).",
    },
    CommandDef {
        name: "admin-site",
        group: CommandGroup::Admin,
        usage: "/admin-site",
        summary: "Open the administration page (users, roles, room passwords).",
    },
    CommandDef {
        name: "matrix",
        group: CommandGroup::User,
        usage: "/matrix [@user:server]",
        summary: "Open the Matrix chat panel (optionally start a direct chat).",
    },
    CommandDef {
        name: "reload",
        group: CommandGroup::User,
        usage: "/reload",
        summary: "Reload the app, exactly like the browser's reload \u{2014} also works in the desktop app.",
    },
];

/// The `COMMANDS` table.
pub fn registry() -> &'static [CommandDef] {
    COMMANDS
}

/// `findCommand(name)`: strips ONE leading `/`, then trims and lower-cases. `" /afk"` is not found
/// (the slash is not at index 0 when the strip runs).
pub fn lookup(name: &str) -> Option<&'static CommandDef> {
    let stripped = name.strip_prefix('/').unwrap_or(name);
    let key = js::trim(stripped).to_lowercase();
    COMMANDS.iter().find(|c| c.name == key)
}

/// `mayRunCommand`.
pub fn may_run(def: &CommandDef, is_admin: bool) -> bool {
    def.group == CommandGroup::User || is_admin
}

/// `commandsForGroup(isAdmin)`: the registry order, admin rows only for an admin.
pub fn commands_for_group(is_admin: bool) -> Vec<&'static CommandDef> {
    COMMANDS
        .iter()
        .filter(|c| is_admin || c.group == CommandGroup::User)
        .collect()
}

/// What a submitted chat line turns into (`chatUI.ts` `submit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submit {
    /// Not a command: send room message `chat {text}`.
    Chat(String),
    /// A local system line (help output, unknown command, admin-only refusal).
    System(String),
    /// One of the client-only commands (`admin-site`, `reload`, `matrix`); see [`client_command`].
    Client {
        /// Lower-cased command name.
        name: String,
        /// Arguments joined with single spaces.
        args: String,
    },
    /// Send room message `command {name, args}` (the server re-checks the group).
    Send {
        /// Canonical registry name.
        name: String,
        /// Arguments joined with single spaces.
        args: String,
    },
}

/// The names handled in the client before the registry lookup.
pub const CLIENT_ONLY: &[&str] = &["admin-site", "reload", "matrix"];

/// Routes one submitted line (3.04). `/help` is ALWAYS local and never sent.
pub fn submit(text: &str, is_admin: bool) -> Submit {
    if !text.starts_with('/') {
        return Submit::Chat(text.to_owned());
    }
    let body = js::trim(&text[1..]);
    let mut parts = body.split(js::is_js_whitespace).filter(|s| !s.is_empty());
    // `"".split(/\s+/)` is `[""]`: an empty body gives the empty name and no arguments.
    let name = parts.next().unwrap_or("").to_lowercase();
    let args = parts.collect::<Vec<_>>().join(" ");
    if name == "help" {
        return Submit::System(show_help(&args, is_admin));
    }
    if CLIENT_ONLY.contains(&name.as_str()) {
        return Submit::Client { name, args };
    }
    match lookup(&name) {
        None => Submit::System(format!("Unknown command: /{name}. Try /help.")),
        Some(spec) if !may_run(spec, is_admin) => {
            Submit::System(format!("/{} is for admins only.", spec.name))
        }
        Some(spec) => Submit::Send {
            name: spec.name.to_owned(),
            args,
        },
    }
}

/// `showHelp(arg)`: the system line for `/help [command]`.
pub fn show_help(arg: &str, is_admin: bool) -> String {
    let q = js::trim(arg);
    if q.is_empty() {
        let names: Vec<String> = commands_for_group(is_admin)
            .iter()
            .map(|c| format!("/{}", c.name))
            .collect();
        return format!(
            "Commands: {}. Use /help <command> for details.",
            names.join(", ")
        );
    }
    match lookup(q) {
        Some(spec) if may_run(spec, is_admin) => {
            format!("{} \u{2014} {}", spec.usage, spec.summary)
        }
        _ => format!("No such command: /{}", q.strip_prefix('/').unwrap_or(q)),
    }
}

/// What a client-only command does (`OfficeScene.ts:5645-5677`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientOutcome {
    /// Print a system line only.
    System(String),
    /// Open the admin overlay.
    OpenAdmin,
    /// Print `Reloading…` and reload the app (desktop: `reloadApp`).
    Reload,
    /// Open the Matrix panel, with a direct chat when an id was given.
    OpenMatrix {
        /// `@user:server` to start a DM with.
        dm: Option<String>,
    },
}

/// `/matrix` argument check: `^@[^:\s]+:[^:\s]+$`.
pub fn is_matrix_user_id(arg: &str) -> bool {
    let Some(rest) = arg.strip_prefix('@') else {
        return false;
    };
    let Some((user, server)) = rest.split_once(':') else {
        return false;
    };
    let ok = |s: &str| !s.is_empty() && !s.contains(':') && !s.chars().any(js::is_js_whitespace);
    ok(user) && ok(server)
}

/// Runs a client-only command. `viewer_ready` is whether `viewerIdentity` has arrived.
pub fn client_command(name: &str, args: &str, is_admin: bool, viewer_ready: bool) -> ClientOutcome {
    match name {
        "admin-site" if !is_admin => {
            ClientOutcome::System("/admin-site is for admins only.".into())
        }
        "admin-site" => ClientOutcome::OpenAdmin,
        "reload" => ClientOutcome::Reload,
        _ => {
            if !viewer_ready {
                return ClientOutcome::System(
                    "Still connecting \u{2014} try again in a moment.".into(),
                );
            }
            if args.is_empty() {
                ClientOutcome::OpenMatrix { dm: None }
            } else if is_matrix_user_id(args) {
                ClientOutcome::OpenMatrix {
                    dm: Some(args.to_owned()),
                }
            } else {
                ClientOutcome::System("Usage: /matrix [@user:server]".into())
            }
        }
    }
}

/// The result of Tab on a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Completion {
    /// Nothing to do.
    Nothing,
    /// Replace the input with this text.
    SetInput(String),
    /// Print this system line (`Commands: /a, /b`).
    System(String),
}

/// Tab completion for a line starting with `/` and containing no whitespace after the name.
pub fn complete(input: &str, is_admin: bool) -> Completion {
    let Some(prefix) = input.strip_prefix('/') else {
        return Completion::Nothing;
    };
    if prefix.chars().any(js::is_js_whitespace) {
        return Completion::Nothing;
    }
    let lower = prefix.to_lowercase();
    let cands: Vec<&str> = commands_for_group(is_admin)
        .into_iter()
        .map(|c| c.name)
        .filter(|n| n.starts_with(&lower))
        .collect();
    match cands.len() {
        0 => Completion::Nothing,
        1 => Completion::SetInput(format!("/{} ", cands[0])),
        _ => {
            let lcp = common_prefix(&cands);
            if lcp.chars().count() > prefix.chars().count() {
                Completion::SetInput(format!("/{lcp}"))
            } else {
                let list: Vec<String> = cands.iter().map(|n| format!("/{n}")).collect();
                Completion::System(format!("Commands: {}", list.join(", ")))
            }
        }
    }
}

fn common_prefix(names: &[&str]) -> String {
    let mut lcp: String = names[0].to_owned();
    for n in &names[1..] {
        let common = lcp
            .chars()
            .zip(n.chars())
            .take_while(|(a, b)| a == b)
            .count();
        lcp = lcp.chars().take(common).collect();
    }
    lcp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_order_and_groups() {
        assert_eq!(COMMANDS.len(), 13);
        assert_eq!(COMMANDS[0].name, "help");
        assert_eq!(COMMANDS[12].name, "reload");
        assert_eq!(commands_for_group(false).len(), 7);
        assert_eq!(commands_for_group(true).len(), 13);
    }

    #[test]
    fn lookup_strips_one_slash_only() {
        assert!(lookup("/afk").is_some());
        assert!(lookup("  AFK ").is_some());
        assert!(lookup("/ afk").is_some());
        assert!(lookup(" /afk").is_none());
        assert!(lookup("//afk").is_none());
        assert!(lookup("").is_none());
    }

    #[test]
    fn routing() {
        assert_eq!(submit("hi", false), Submit::Chat("hi".into()));
        assert_eq!(
            submit("/AFK", false),
            Submit::Send {
                name: "afk".into(),
                args: String::new()
            }
        );
        assert_eq!(
            submit("/race   hard  now", false),
            Submit::Send {
                name: "race".into(),
                args: "hard now".into()
            }
        );
        assert_eq!(
            submit("/kick bob", false),
            Submit::System("/kick is for admins only.".into())
        );
        assert_eq!(
            submit("/nope x", true),
            Submit::System("Unknown command: /nope. Try /help.".into())
        );
        assert_eq!(
            submit("/", false),
            Submit::System("Unknown command: /. Try /help.".into())
        );
        assert!(matches!(submit("/reload", false), Submit::Client { .. }));
        assert!(matches!(submit("/help", false), Submit::System(_)));
    }

    #[test]
    fn help_lines() {
        assert!(show_help("", false).starts_with("Commands: /help, /race"));
        assert!(!show_help("", false).contains("/kick"));
        assert_eq!(
            show_help("/afk", false),
            format!("{} \u{2014} {}", "/afk", COMMANDS[3].summary)
        );
        assert_eq!(show_help("kick", false), "No such command: /kick");
        assert_eq!(show_help("//x", false), "No such command: //x");
    }

    #[test]
    fn client_commands() {
        assert_eq!(
            client_command("admin-site", "", false, true),
            ClientOutcome::System("/admin-site is for admins only.".into())
        );
        assert_eq!(
            client_command("admin-site", "", true, true),
            ClientOutcome::OpenAdmin
        );
        assert_eq!(
            client_command("matrix", "@a:b.c", false, true),
            ClientOutcome::OpenMatrix {
                dm: Some("@a:b.c".into())
            }
        );
        assert_eq!(
            client_command("matrix", "alice", false, true),
            ClientOutcome::System("Usage: /matrix [@user:server]".into())
        );
        assert!(matches!(
            client_command("matrix", "", false, false),
            ClientOutcome::System(_)
        ));
        assert!(
            !is_matrix_user_id("@a:b:c")
                && !is_matrix_user_id("@:b")
                && !is_matrix_user_id("@a b:c")
        );
    }

    #[test]
    fn tab_completion() {
        assert_eq!(complete("/af", false), Completion::SetInput("/afk ".into()));
        assert_eq!(complete("/zzz", false), Completion::Nothing);
        assert_eq!(complete("/afk x", false), Completion::Nothing);
        assert_eq!(
            complete("/re", true),
            Completion::System("Commands: /remove-admin, /reload".into())
        );
        assert_eq!(
            complete("/s", false),
            Completion::SetInput("/season ".into())
        );
        assert_eq!(complete("/s", true), Completion::SetInput("/se".into()));
    }
}
