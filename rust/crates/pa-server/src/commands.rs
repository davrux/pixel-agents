//! Slash commands: `SimRoom.runCommand` (race, season, afk) and `rooms/accountCommands.ts`
//! (users, add, delete, set-admin, remove-admin, kick). The group gate (`mayRunCommand`) ran
//! before this; feedback goes back to the caller as `system` lines.

use pa_api::bus::ControlEvent;
use pa_api::user_store::{MIN_PASSWORD_LEN, Role, is_valid_password};
use pa_race::race_state::RacePhase;
use pa_race::racer_names::RaceDifficulty;
use pa_world::commands::CommandSpec;
use serde_json::json;

use crate::room::{Ctx, Sid, Zone};

impl Zone {
    pub fn run_command(&mut self, ctx: &mut Ctx, sid: Sid, spec: &CommandSpec, arg_str: &str) {
        let args: Vec<&str> = arg_str.split_whitespace().collect();
        let Some(me) = self.auth(sid).cloned() else { return };
        // Account management on a shared database belongs to the server that owns it: a delete
        // here would not kick the account off Node, nor clear Node's view of its zones.
        if ctx.api.config.shared_db && matches!(spec.name, "add" | "delete" | "set-admin" | "remove-admin") {
            return ctx.system(sid, crate::handlers::GUEST_REFUSAL);
        }
        match spec.name {
            "race" => {
                if self.os.race_track().is_none() {
                    return ctx.system(sid, "There is no race track in this zone.");
                }
                if args.first() == Some(&"stop") {
                    self.os.abandon_race();
                    self.broadcast(
                        ctx,
                        json!({ "type": "system", "text": format!("{} called the race off.", me.username) }),
                    );
                    return;
                }
                if self.os.race_info().phase != RacePhase::Idle {
                    return ctx.system(sid, "A race is already under way.");
                }
                if let Some(a) = args.first() {
                    let Some(d) = RaceDifficulty::parse(a) else {
                        return ctx.system(sid, "Difficulty is easy, medium or hard.");
                    };
                    self.os.set_race_setup(&pa_sim::engine::office_state::RaceSetupPatch {
                        difficulty: Some(d.as_str().to_owned()),
                        ..Default::default()
                    });
                }
                self.start_configured_race(ctx, sid, &me.username);
            }
            "season" => {
                if self.os.race_track().is_none() {
                    return ctx.system(sid, "There is no race track in this zone.");
                }
                let m = self.race_records_message(ctx.api);
                ctx.send(sid, m);
                let m = self.season_message(ctx.api);
                ctx.send(sid, m);
            }
            "afk" => {
                let Some(id) = self.player_of(sid) else { return };
                let now = self.os.set_player_afk(id, None).unwrap_or(false);
                ctx.system(
                    sid,
                    if now {
                        "You are now afk — move or run /afk to clear it."
                    } else {
                        "afk cleared."
                    },
                );
            }
            _ => {
                let label = self.config.label.clone();
                let here = self.id.clone();
                run_account_command(ctx, sid, spec, &args, &me.user_id, &label, &here);
            }
        }
    }
}

/// `★` for an admin account.
fn star(ctx: &Ctx, user_id: &str) -> &'static str {
    if ctx.api.users.get(user_id).is_some_and(|u| u.is_admin) {
        " ★"
    } else {
        ""
    }
}

/// `runAccountCommand`: false when `spec` is not one of the global account commands.
pub fn run_account_command(
    ctx: &mut Ctx,
    sid: Sid,
    spec: &CommandSpec,
    args: &[&str],
    me: &str,
    here_label: &str,
    here_id: &str,
) -> bool {
    let norm = |i: usize| pa_api::auth::normalize_login_id(args.get(i).copied().unwrap_or(""));
    let usage = format!("Usage: {}", spec.usage);
    match spec.name {
        "users" => {
            let mode = args.first().map(|a| a.to_lowercase());
            let text = match mode.as_deref() {
                Some("all") => {
                    let users = ctx.api.users.list();
                    if users.is_empty() {
                        "No users registered.".to_owned()
                    } else {
                        let lines: Vec<String> = users
                            .iter()
                            .map(|u| {
                                format!(
                                    "• {} ({}){} — {}",
                                    u.display_name(),
                                    u.user_id,
                                    star(ctx, &u.user_id),
                                    ctx.api.presence.zone_of(&u.user_id).unwrap_or_else(|| "offline".into())
                                )
                            })
                            .collect();
                        format!("All users ({}):\n{}", users.len(), lines.join("\n"))
                    }
                }
                Some("online") => {
                    let mut all = ctx.api.presence.list();
                    all.sort_by(|a, b| a.zone.cmp(&b.zone).then(a.name.cmp(&b.name)));
                    if all.is_empty() {
                        "No users online.".to_owned()
                    } else {
                        let lines: Vec<String> = all
                            .iter()
                            .map(|u| format!("• {} ({}){} — {}", u.name, u.user_id, star(ctx, &u.user_id), u.zone))
                            .collect();
                        format!("Online users ({}):\n{}", all.len(), lines.join("\n"))
                    }
                }
                _ => {
                    let here: Vec<_> = ctx
                        .api
                        .presence
                        .list()
                        .into_iter()
                        .filter(|u| u.zone == here_id)
                        .collect();
                    if here.is_empty() {
                        format!("No users in {here_label}.")
                    } else {
                        let lines: Vec<String> = here
                            .iter()
                            .map(|u| format!("• {} ({}){}", u.name, u.user_id, star(ctx, &u.user_id)))
                            .collect();
                        format!("Users in {here_label} ({}):\n{}", here.len(), lines.join("\n"))
                    }
                }
            };
            ctx.system(sid, text);
            true
        }
        "add" => {
            let (Some(login), Some(pw)) = (args.first(), args.get(1)) else {
                ctx.system(sid, usage);
                return true;
            };
            if !is_valid_password(pw) {
                ctx.system(sid, format!("Password must be at least {MIN_PASSWORD_LEN} characters."));
                return true;
            }
            if ctx.api.users.exists(login) {
                ctx.system(
                    sid,
                    format!("User \"{}\" already exists.", pa_api::auth::normalize_login_id(login)),
                );
                return true;
            }
            match ctx.api.users.create_user(login, pw, Role::User) {
                Ok(u) => ctx.system(sid, format!("Created user \"{}\".", u.user_id)),
                Err(e) => ctx.system(sid, format!("Could not create the user: {e}.")),
            }
            true
        }
        "delete" => {
            let login = norm(0);
            if login.is_empty() {
                ctx.system(sid, usage);
                return true;
            }
            if login == me {
                ctx.system(sid, "You can't delete yourself.");
                return true;
            }
            if !ctx.api.users.delete_user(&login) {
                ctx.system(sid, format!("No such user: \"{login}\"."));
                return true;
            }
            ctx.api.bus.emit(ControlEvent::Kick { user_id: login.clone() });
            ctx.api.app.delete_player_avatar(&login);
            ctx.api.zones.disown_zones_of(&login);
            ctx.api.meetings.leave_all(&login);
            ctx.api.bus.emit(ControlEvent::UserDeleted { user_id: login.clone() });
            ctx.system(sid, format!("Deleted user \"{login}\" and its data."));
            true
        }
        "set-admin" | "remove-admin" => {
            let on = spec.name == "set-admin";
            let login = norm(0);
            if login.is_empty() {
                ctx.system(sid, usage);
                return true;
            }
            if !on && login == me {
                ctx.system(sid, "You can't remove your own admin rights.");
                return true;
            }
            if !ctx.api.users.exists(&login) {
                ctx.system(sid, format!("No such user: \"{login}\"."));
                return true;
            }
            ctx.api.users.set_admin(&login, on);
            ctx.system(
                sid,
                format!(
                    "{login} is {} (takes effect on their next login).",
                    if on { "now a global admin" } else { "no longer an admin" }
                ),
            );
            true
        }
        "kick" => {
            let login = norm(0);
            if login.is_empty() {
                ctx.system(sid, usage);
                return true;
            }
            if login == me {
                ctx.system(sid, "You can't kick yourself.");
                return true;
            }
            if ctx.api.presence.zone_of(&login).is_none() {
                ctx.system(sid, format!("\"{login}\" is not online."));
                return true;
            }
            ctx.api.bus.emit(ControlEvent::Kick { user_id: login.clone() });
            ctx.system(sid, format!("Kicked \"{login}\"."));
            true
        }
        _ => false,
    }
}
