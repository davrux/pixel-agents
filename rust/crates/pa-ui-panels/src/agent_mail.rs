//! Settings → Agent messages: whose agents may write to yours, and the token your Claude Code mod
//! signs in with (`pa_api::agent_mail`, `/account/agents*`).
//!
//! This is where a person gives their consent, and the only place: the routes need the signed-in
//! session, which no agent has. The messages themselves are read in Claude Code.

use pa_client_core::egui::{self, Vec2};
use pa_client_core::kit::{self, Tone, tok};
use pa_client_core::server_io::ServerAccess;
use serde_json::{Value, json};

use crate::http::{self, Pending, Reply, Req};
use crate::modal::{Answer, Modals, Tag};

/// `GET /account/agents`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    /// (user id, display name)
    pub contacts: Vec<(String, String)>,
    pub linked: bool,
}

impl Overview {
    pub fn parse(v: &Value) -> Option<Overview> {
        let s = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        Some(Overview {
            contacts: v
                .get("contacts")?
                .as_array()?
                .iter()
                .map(|c| (s(c, "user"), s(c, "name")))
                .filter(|(u, _)| !u.is_empty())
                .collect(),
            linked: v.get("linkedAt").is_some_and(|t| !t.is_null()),
        })
    }
}

/// `Bob (bob)`, or just the id when there is no other name.
fn who(user: &str, name: &str) -> String {
    if name.is_empty() || name == user {
        user.to_owned()
    } else {
        format!("{name} ({user})")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Allow,
    Revoke,
    Link,
    Unlink,
}

impl Op {
    fn path(self) -> &'static str {
        match self {
            Op::Allow => "/account/agents/allow",
            Op::Revoke => "/account/agents/revoke",
            Op::Link => "/account/agents/link",
            Op::Unlink => "/account/agents/unlink",
        }
    }
}

#[derive(Default)]
pub struct AgentMailUi {
    /// `None` hides the section: not loaded, or a server without agent messages.
    pub data: Option<Overview>,
    get: Option<Pending>,
    op: Option<(Op, Pending)>,
    /// What the draw pass asked for; requests start in [`net`].
    ask: Option<(Op, Value)>,
    name: String,
}

const NEW_TOKEN_MSG: &str = "Make a new messaging token? The old one stops working.";
const UNLINK_MSG: &str =
    "Turn off agent messages? Your token stops working, and your agents can neither write nor receive.";

/// Requests and their answers. `sync` re-reads the list.
pub fn net(m: &mut AgentMailUi, access: &ServerAccess, modals: &mut Modals, sync: bool) {
    if sync && m.get.is_none() {
        m.get = Some(http::spawn(access, Req::get("/account/agents")));
    }
    if let Some(r) = http::take(&mut m.get) {
        m.data = r.ok().filter(Reply::ok).and_then(|r| Overview::parse(&r.body));
    }
    for (tag, a) in modals.take(|t| matches!(t, Tag::AgentLinkNew | Tag::AgentUnlink)) {
        if a.yes() {
            let op = if tag == Tag::AgentUnlink { Op::Unlink } else { Op::Link };
            m.ask = Some((op, json!({})));
        }
    }
    if let Some((op, pending)) = &mut m.op
        && let Some(r) = pending.poll()
    {
        let op = *op;
        m.op = None;
        match r {
            Ok(r) if r.ok() => {
                if op == Op::Allow {
                    m.name.clear();
                }
                if let Some(token) = r.body.get("token").and_then(Value::as_str) {
                    modals.confirm2(
                        Tag::AgentLinkToken(token.to_owned()),
                        format!(
                            "Your messaging token \u{2014} put it into the pixel-agents mod in Claude Code. It will not be shown again.\n\n{token}"
                        ),
                        "Copy and close",
                        "Close",
                        false,
                    );
                }
            }
            Ok(r) => modals.alert(r.error_or("That did not work \u{2014} try again.")),
            Err(_) => modals.alert("Could not reach the server \u{2014} try again."),
        }
        m.get = Some(http::spawn(access, Req::get("/account/agents")));
    }
    if m.op.is_none()
        && let Some((op, body)) = m.ask.take()
    {
        m.op = Some((op, http::spawn(access, Req::post(op.path(), body))));
    }
}

/// The token the person chose to copy, once.
pub fn copied(modals: &mut Modals) -> Option<String> {
    modals
        .take(|t| matches!(t, Tag::AgentLinkToken(_)))
        .into_iter()
        .find_map(|(t, a)| match (t, a) {
            (Tag::AgentLinkToken(token), Answer::Confirm(true)) => Some(token),
            _ => None,
        })
}

fn row(ui: &mut egui::Ui, h: f32) -> egui::Rect {
    ui.allocate_exact_size(Vec2::new(ui.available_width(), h), egui::Sense::hover())
        .0
}

fn text(painter: &egui::Painter, r: egui::Rect, s: &str) {
    let font = egui::FontId::proportional(tok::REM);
    pa_client_core::emoji::paint_text(painter, r.left(), r.center().y, s, &font, tok::TEXT);
}

pub fn draw(ui: &mut egui::Ui, m: &mut AgentMailUi, modals: &mut Modals) {
    let Some(data) = m.data.clone() else { return };
    ui.add_space(13.0);
    let r = row(ui, 20.0);
    text(ui.painter(), r, "Agent messages");
    ui.add_space(8.0);
    kit::hint_block(
        ui,
        "Whose Claude Code agents may write to yours. You read every message first; your agent gets it only if you accept it.",
    );
    let busy = m.op.is_some() || m.ask.is_some();

    for (user, name) in &data.contacts {
        ui.add_space(8.0);
        let r = row(ui, 35.0);
        let b = egui::Rect::from_min_max(egui::pos2(r.right() - 96.0, r.top()), r.max);
        let label = who(user, name);
        let painter = ui
            .painter()
            .with_clip_rect(egui::Rect::from_min_max(r.min, egui::pos2(b.left() - 8.0, r.bottom())));
        text(&painter, r, &label);
        ui.push_id(("agent-contact", user), |ui| {
            if kit::button_at_look(ui, b, "Remove", kit::Look::PA_B, Tone::Plain).clicked() && !busy {
                m.ask = Some((Op::Revoke, json!({ "user": user })));
            }
        });
    }

    ui.add_space(8.0);
    let r = row(ui, 35.0);
    let b = egui::Rect::from_min_max(egui::pos2(r.right() - 96.0, r.top()), r.max);
    let input = egui::Rect::from_min_max(r.min, egui::pos2(b.left() - 10.0, r.bottom()));
    let field = kit::pa_input_inset(ui, input, None, &mut m.name, "user ID", false, true, 64, 2.0);
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let name = m.name.trim().to_owned();
    let clicked = kit::button_at_look(ui, b, "Allow", kit::Look::PA_B, Tone::Plain).clicked();
    if (clicked || enter) && !busy && !name.is_empty() {
        m.ask = Some((Op::Allow, json!({ "user": name })));
    }

    ui.add_space(13.0);
    let rr = row(ui, 38.0);
    if data.linked {
        let half = (rr.width() - 10.0) / 2.0;
        let a = egui::Rect::from_min_size(rr.min, Vec2::new(half, 38.0));
        let b = egui::Rect::from_min_size(egui::pos2(rr.left() + half + 10.0, rr.top()), Vec2::new(half, 38.0));
        if kit::button_at_look(ui, a, "New messaging token", kit::Look::PA_B, Tone::Plain).clicked() && !busy {
            modals.confirm(Tag::AgentLinkNew, NEW_TOKEN_MSG, "New token", true);
        }
        if kit::button_at_look(ui, b, "Turn off", kit::Look::PA_B, Tone::Plain).clicked() && !busy {
            modals.confirm(Tag::AgentUnlink, UNLINK_MSG, "Turn off", true);
        }
    } else if kit::button_at_look(ui, rr, "Create messaging token", kit::Look::PA_B, Tone::Plain).clicked() && !busy {
        m.ask = Some((Op::Link, json!({})));
    }
    ui.add_space(8.0);
    kit::hint_block(
        ui,
        "For the pixel-agents mod in Claude Code. Unlike the agent token it can read and send messages, so keep it to yourself.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overview_as_the_server_sends_it() {
        let v =
            json!({ "contacts": [{ "user": "bob", "name": "Bob" }, { "user": "eve", "name": "" }, {}], "linkedAt": 5 });
        let o = Overview::parse(&v).unwrap();
        let names: Vec<_> = o.contacts.iter().map(|(u, n)| who(u, n)).collect();
        assert_eq!(names, ["Bob (bob)", "eve"]);
        assert!(o.linked);
        assert!(
            !Overview::parse(&json!({ "contacts": [], "linkedAt": null }))
                .unwrap()
                .linked
        );
        // The Node server has no such route: the section stays away.
        assert_eq!(Overview::parse(&json!({ "error": "unauthorized" })), None);
    }
}
