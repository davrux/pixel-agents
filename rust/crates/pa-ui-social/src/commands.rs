//! Routing a submitted chat line, `/help` and TAB completion (ui.md §3.6, UI-54..56); the registry
//! itself is `pa_world::commands`.
//! TS: `shared/src/commands.ts`, `client/src/ui/chatUI.ts` (`submit`, `showHelp`, `autocomplete`),
//! `OfficeScene.clientCommand`.

pub use pa_world::commands::{COMMANDS, CommandGroup as Group, CommandSpec as Command};

/// `findCommand(name)` (the registry is `pa_world::commands`).
pub fn find(name: &str) -> Option<&'static Command> {
    pa_world::commands::find_command(name)
}

/// `mayRunCommand`.
pub fn may_run(c: &Command, is_admin: bool) -> bool {
    pa_world::commands::may_run_command(c, is_admin)
}

/// `commandsForGroup(isAdmin)`.
pub fn for_group(is_admin: bool) -> impl Iterator<Item = &'static Command> {
    pa_world::commands::commands_for_group(is_admin)
}

/// `/help [q]`.
pub fn help(arg: &str, is_admin: bool) -> String {
    let q = arg.trim();
    if q.is_empty() {
        let names: Vec<String> = for_group(is_admin).map(|c| format!("/{}", c.name)).collect();
        return format!("Commands: {}. Use /help <command> for details.", names.join(", "));
    }
    match find(q) {
        Some(c) if may_run(c, is_admin) => format!("{} \u{2014} {}", c.usage, c.summary),
        _ => format!("No such command: /{}", q.strip_prefix('/').unwrap_or(q)),
    }
}

/// What a submitted line does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Room message `chat {text}`.
    Chat(String),
    /// Room message `command {name, args}`.
    Command { name: String, args: String },
    /// Local system lines only.
    System(String),
    /// Open the admin overlay (`/admin-site` for an admin).
    OpenAdmin,
    /// `Reloading…`, then reload.
    Reload,
    /// Open the Matrix window, with a direct chat when an id was given.
    OpenMatrix(Option<String>),
}

/// `^@[^:\s]+:[^:\s]+$`.
pub fn is_matrix_user_id(arg: &str) -> bool {
    let Some(rest) = arg.strip_prefix('@') else {
        return false;
    };
    let Some((user, server)) = rest.split_once(':') else {
        return false;
    };
    let ok = |s: &str| !s.is_empty() && !s.contains(':') && !s.chars().any(char::is_whitespace);
    ok(user) && ok(server)
}

/// Route one submitted (trimmed, non-empty) line, in the TS order: not a command is chat; `help`
/// is local; the client's own commands; unknown and admin-only refusals; else `command`.
pub fn route(text: &str, is_admin: bool, identity_known: bool) -> Outcome {
    let Some(body) = text.strip_prefix('/') else {
        return Outcome::Chat(text.to_owned());
    };
    let mut parts = body.split_whitespace();
    let name = parts.next().unwrap_or("").to_lowercase();
    let args = parts.collect::<Vec<_>>().join(" ");
    match name.as_str() {
        "help" => return Outcome::System(help(&args, is_admin)),
        "admin-site" if !is_admin => return Outcome::System("/admin-site is for admins only.".into()),
        "admin-site" => return Outcome::OpenAdmin,
        "reload" => return Outcome::Reload,
        "matrix" => {
            let a = args.trim();
            return if !identity_known {
                Outcome::System("Still connecting \u{2014} try again in a moment.".into())
            } else if a.is_empty() {
                Outcome::OpenMatrix(None)
            } else if is_matrix_user_id(a) {
                Outcome::OpenMatrix(Some(a.to_owned()))
            } else {
                Outcome::System("Usage: /matrix [@user:server]".into())
            };
        }
        _ => {}
    }
    match find(&name) {
        None => Outcome::System(format!("Unknown command: /{name}. Try /help.")),
        Some(c) if !may_run(c, is_admin) => Outcome::System(format!("/{} is for admins only.", c.name)),
        Some(c) => Outcome::Command {
            name: c.name.to_owned(),
            args,
        },
    }
}

/// What TAB does to the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Completion {
    Nothing,
    /// Replace the input.
    Input(String),
    /// Several matches and nothing to add: list them as a system line.
    List(String),
}

/// TAB completion: only for `/prefix` with no whitespace yet.
pub fn complete(input: &str, is_admin: bool) -> Completion {
    let Some(after) = input.strip_prefix('/') else {
        return Completion::Nothing;
    };
    if after.chars().any(char::is_whitespace) {
        return Completion::Nothing;
    }
    let prefix = after.to_lowercase();
    let matches: Vec<&str> = for_group(is_admin)
        .map(|c| c.name)
        .filter(|n| n.starts_with(&prefix))
        .collect();
    match matches.as_slice() {
        [] => Completion::Nothing,
        [one] => Completion::Input(format!("/{one} ")),
        [first, rest @ ..] => {
            let mut lcp: &str = first;
            for n in rest {
                let common: usize = lcp
                    .chars()
                    .zip(n.chars())
                    .take_while(|(a, b)| a == b)
                    .map(|(a, _)| a.len_utf8())
                    .sum();
                lcp = &lcp[..common];
            }
            if lcp.chars().count() > prefix.chars().count() {
                Completion::Input(format!("/{lcp}"))
            } else {
                let list: Vec<String> = matches.iter().map(|n| format!("/{n}")).collect();
                Completion::List(format!("Commands: {}", list.join(", ")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_chat() {
        assert_eq!(route("hello", false, true), Outcome::Chat("hello".into()));
    }

    #[test]
    fn args_collapse_whitespace() {
        assert_eq!(
            route("/RACE   easy  now", false, true),
            Outcome::Command {
                name: "race".into(),
                args: "easy now".into()
            }
        );
    }

    #[test]
    fn unknown_and_admin_only() {
        assert_eq!(
            route("/nope", false, true),
            Outcome::System("Unknown command: /nope. Try /help.".into())
        );
        assert_eq!(
            route("/kick bob", false, true),
            Outcome::System("/kick is for admins only.".into())
        );
        assert_eq!(
            route("/kick bob", true, true),
            Outcome::Command {
                name: "kick".into(),
                args: "bob".into()
            }
        );
        assert_eq!(
            route("/", false, true),
            Outcome::System("Unknown command: /. Try /help.".into())
        );
    }

    #[test]
    fn help_lines() {
        assert_eq!(
            help("", false),
            "Commands: /help, /race, /season, /afk, /users, /matrix, /reload. Use /help <command> for details."
        );
        assert_eq!(
            help("/afk", false),
            "/afk \u{2014} Toggle an \"afk\" marker over your avatar; it clears when you move or run /afk again."
        );
        assert_eq!(help("kick", false), "No such command: /kick");
        assert!(matches!(route("/help", true, true), Outcome::System(s) if s.contains("/kick")));
    }

    #[test]
    fn client_commands() {
        assert_eq!(route("/reload", false, true), Outcome::Reload);
        assert_eq!(
            route("/admin-site", false, true),
            Outcome::System("/admin-site is for admins only.".into())
        );
        assert_eq!(route("/admin-site", true, true), Outcome::OpenAdmin);
        assert_eq!(
            route("/matrix", false, false),
            Outcome::System("Still connecting \u{2014} try again in a moment.".into())
        );
        assert_eq!(route("/matrix", false, true), Outcome::OpenMatrix(None));
        assert_eq!(
            route("/matrix @a:b.c", false, true),
            Outcome::OpenMatrix(Some("@a:b.c".into()))
        );
        assert_eq!(
            route("/matrix bob", false, true),
            Outcome::System("Usage: /matrix [@user:server]".into())
        );
    }

    #[test]
    fn matrix_ids() {
        assert!(is_matrix_user_id("@a:b"));
        assert!(!is_matrix_user_id("a:b"));
        assert!(!is_matrix_user_id("@a:b:c"));
        assert!(!is_matrix_user_id("@:b"));
    }

    #[test]
    fn tab_completion() {
        assert_eq!(complete("/af", false), Completion::Input("/afk ".into()));
        assert_eq!(
            complete("/r", false),
            Completion::List("Commands: /race, /reload".into())
        );
        assert_eq!(
            complete("/re", true),
            Completion::List("Commands: /remove-admin, /reload".into())
        );
        assert_eq!(complete("/s", true), Completion::Input("/se".into()));
        assert_eq!(
            complete("/se", true),
            Completion::List("Commands: /season, /set-admin".into())
        );
        assert_eq!(complete("/sea", true), Completion::Input("/season ".into()));
        assert_eq!(complete("/afk x", false), Completion::Nothing);
        assert_eq!(complete("hi", false), Completion::Nothing);
        assert_eq!(complete("/zz", false), Completion::Nothing);
    }

    #[test]
    fn lcp_extends_the_prefix() {
        // admin: remove-admin, reload, race → "/r" lists; "/rem" completes.
        assert_eq!(complete("/rem", true), Completion::Input("/remove-admin ".into()));
    }

    #[test]
    fn find_uses_the_shared_registry() {
        assert!(find("/afk").is_some());
        assert!(find(" AFK ").is_some());
        assert_eq!(COMMANDS.len(), 13);
        assert!(COMMANDS.iter().any(|c| c.name == "kick" && c.group == Group::Admin));
    }
}
