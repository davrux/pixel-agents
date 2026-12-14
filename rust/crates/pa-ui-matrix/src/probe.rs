//! Probe only: the Matrix window held in the states the comparison tool names, with no homeserver,
//! no keyring and no stored session (`PIXEL_RS_PROBE` step `matrix <variant>`).
//!
//! The original's shots run against a fake homeserver (`native/tools/ui-compare/shots/matrix.mts`,
//! the `FIXTURE`): the same rooms, people, messages and times are staged here by feeding the SAME
//! events the service would send through [`Chat::apply`], so the views draw from the real model.
//! The clock is pinned to the fixture's 2026-12-01 12:00 local time ([`pin_clock`]).
//! Nothing here touches protocol, network, session or crypto code, and none of it runs unless the
//! probe asks.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

use pa_matrix::model::ops::MemberVm;
use pa_matrix::model::{Diff, EventVm, Membership, ReactionVm, ReaderVm, ReplyVm, RoomRowVm, RowKind, SendState, ThreadInfoVm};
use pa_matrix::model::attach::{FileContent, ImageContent};
use pa_matrix::session::{BackupStatus, ConnStatus, CryptoState, DeviceInfo, Devices, SessionSignal};
use pa_matrix::{MatrixEvent, RoomKey};
use serde_json::json;

use crate::manage::Members;
use crate::state::{Chat, View};

static PINNED_NOW: AtomicI64 = AtomicI64::new(0);

/// The pinned `now` of the fixture (0: the real clock).
pub fn pinned_now() -> i64 {
    PINNED_NOW.load(Ordering::Relaxed)
}

/// 2026-12-01 12:00 in this machine's zone: what the original's fake clock shows.
pub fn pin_clock() -> i64 {
    let t = jiff::civil::date(2026, 12, 1)
        .at(12, 0, 0, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .map(|z| z.timestamp().as_millisecond())
        .unwrap_or(0);
    PINNED_NOW.store(t, Ordering::Relaxed);
    t
}

const MIN: i64 = 60_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;
const ME: &str = "@me:hs.test";
const ADA: &str = "@ada:hs.test";
const GRACE: &str = "@grace:hs.test";
const LINUS: &str = "@linus:hs.test";

fn row(id: &str, name: &str, dm: bool, f: impl FnOnce(&mut RoomRowVm)) -> RoomRowVm {
    let mut r = RoomRowVm {
        room_id: id.to_owned(),
        membership: Membership::Join,
        name: name.to_owned(),
        is_dm: dm,
        is_invite: false,
        encrypted: false,
        joined_count: 2,
        invited_count: 0,
        unread: 0,
        highlight: 0,
        preview: String::new(),
        last_ts: 0,
        inviter_id: String::new(),
        inviter_name: String::new(),
        invite_is_direct: false,
        avatar_mxc: None,
    };
    f(&mut r);
    r
}

fn rooms(now: i64, which: &str) -> Vec<RoomRowVm> {
    if which == "none" {
        return Vec::new();
    }
    let ts = |d: i64| (now - d) as u64;
    vec![
        row("!lunch:hs.test", "Lunch crew", false, |r| {
            r.membership = Membership::Invite;
            r.is_invite = true;
            r.inviter_id = LINUS.into();
            r.inviter_name = "Linus".into();
            r.last_ts = ts(HOUR);
        }),
        row("!mallory:hs.test", "Mallory", true, |r| {
            r.membership = Membership::Invite;
            r.is_invite = true;
            r.invite_is_direct = true;
            r.inviter_id = "@mallory:hs.test".into();
            r.inviter_name = "Mallory".into();
            r.last_ts = ts(2 * HOUR);
        }),
        row("!ada:hs.test", "Ada Lovelace", true, |r| {
            r.unread = 2;
            r.preview = "see you at the standup".into();
            r.last_ts = ts(5 * MIN);
        }),
        row("!crew:hs.test", "Pixel Crew", false, |r| {
            r.unread = 3;
            r.highlight = 1;
            r.joined_count = 4;
            r.preview = "@Tester can you review?".into();
            r.last_ts = ts(20 * MIN);
        }),
        row("!grace:hs.test", "Grace Hopper", true, |r| {
            r.preview = "Great!".into();
            r.last_ts = ts(3 * HOUR - MIN);
        }),
        row("!linus:hs.test", "Linus", true, |r| {
            r.preview = "Pushed the patch".into();
            r.last_ts = ts(2 * DAY);
        }),
        row("!design:hs.test", "Design", false, |r| {
            r.joined_count = 3;
            r.preview = "Mockups are in the folder".into();
            r.last_ts = ts(3 * DAY);
        }),
    ]
}

fn ev(id: &str, sender: &str, name: &str, ts: i64, body: &str, f: impl FnOnce(&mut EventVm)) -> EventVm {
    let mut e = EventVm {
        event_id: Some(id.to_owned()),
        txn_id: None,
        sender: sender.to_owned(),
        sender_name: name.to_owned(),
        ts: ts as u64,
        echo: SendState::Sent,
        redacted: false,
        edited: false,
        in_thread: false,
        kind: RowKind::Message {
            msgtype: "m.text".into(),
            body: body.to_owned(),
            formatted: None,
            content: json!({ "msgtype": "m.text", "body": body }),
            image: None,
            file: None,
        },
        reactions: Vec::new(),
        reply: None,
        thread: None,
        can_edit: sender == ME,
        can_redact: sender == ME,
    };
    f(&mut e);
    e
}

fn msgtype(e: &mut EventVm, t: &str) {
    if let RowKind::Message { msgtype, content, .. } = &mut e.kind {
        *msgtype = t.to_owned();
        content["msgtype"] = json!(t);
    }
}

fn crew_timeline(now: i64) -> Vec<EventVm> {
    let at = |day: i64, h: i64, m: i64| now - day * DAY - 12 * HOUR + h * HOUR + m * MIN;
    let plan = "$plan0001";
    let mine = "$mine0001";
    let mut v = vec![
        ev("$e1", ADA, "Ada Lovelace", at(1, 18, 30), "Kicked off the release branch", |_| {}),
        ev("$e2", ADA, "Ada Lovelace", at(1, 18, 31), "CI is green on all targets", |_| {}),
        ev("$e3", GRACE, "Grace Hopper", at(1, 18, 40), "Nice, thanks for driving this", |_| {}),
        ev(plan, LINUS, "Linus", at(0, 9, 15), "Plan for today:\n- fix the login bug\n- review PRs", |e| {
            if let RowKind::Message { formatted, .. } = &mut e.kind {
                *formatted = Some(
                    "<p><strong>Plan</strong> for today:</p><ul><li>fix the <code>login</code> bug</li><li>review PRs</li></ul>".into(),
                );
            }
            let r = |key: &str, count: u32, mine: bool, names: &[&str]| ReactionVm {
                key: key.into(),
                count,
                mine,
                pending: false,
                sender_names: names.iter().map(|s| (*s).to_owned()).collect(),
            };
            e.reactions = vec![r("\u{1F44D}", 2, true, &["Ada Lovelace", "Tester"]), r("\u{1F389}", 1, false, &["Grace Hopper"])];
        }),
        ev("$e5", ADA, "Ada Lovelace", at(0, 9, 20), "Count me in", |e| {
            e.reply = Some(ReplyVm {
                event_id: plan.into(),
                sender: LINUS.into(),
                sender_name: "Linus".into(),
                text: "Plan for today: - fix the login bug - review PRs".into(),
                missing: false,
            });
        }),
        ev("$shot0001", GRACE, "Grace Hopper", at(0, 9, 30), "screenshot.png", |e| {
            msgtype(e, "m.image");
            if let RowKind::Message { image, .. } = &mut e.kind {
                *image = Some(Box::new(ImageContent {
                    body: "screenshot.png".into(),
                    mimetype: "image/png".into(),
                    size: 48211.0,
                    w: Some(640.0),
                    h: Some(360.0),
                    url: Some("mxc://hs.test/shot".into()),
                    file: None,
                }));
            }
        }),
        ev(mine, ME, "Tester", at(0, 9, 41), "Looks good to me! \u{1F44D}", |e| e.edited = true),
        ev("$e8", GRACE, "Grace Hopper", at(0, 10, 5), "release-notes.pdf", |e| {
            msgtype(e, "m.file");
            if let RowKind::Message { file, .. } = &mut e.kind {
                *file = Some(Box::new(FileContent {
                    msgtype: "m.file".into(),
                    body: "release-notes.pdf".into(),
                    mimetype: "application/pdf".into(),
                    size: 2_411_724.0,
                    url: Some("mxc://hs.test/notes".into()),
                    file: None,
                }));
            }
        }),
        ev("$e9", LINUS, "Linus", at(0, 10, 30), "Deploy finished", |e| msgtype(e, "m.notice")),
        ev("$e10", GRACE, "Grace Hopper", at(0, 10, 31), "waves at everyone", |e| msgtype(e, "m.emote")),
        ev(
            "$e11",
            ADA,
            "Ada Lovelace",
            at(0, 11, 20),
            "The release notes are long on purpose, so that a message wraps over more than one line in a column this narrow.",
            |_| {},
        ),
        ev("$e12", ADA, "Ada Lovelace", at(0, 11, 40), "@Tester can you review?", |_| {}),
    ];
    // The original's stub turns the 9th event into a notice and the 10th into an emote; the file is
    // the 8th and stays a file.
    v[7].can_edit = false;
    v
}

fn members() -> Vec<MemberVm> {
    let m = |id: &str, name: &str| MemberVm { user_id: id.into(), display_name: name.into(), avatar_mxc: None, invited: false };
    vec![m(ADA, "Ada Lovelace"), m(GRACE, "Grace Hopper"), m(LINUS, "Linus"), m(ME, "Tester")]
}

fn sign_in(chat: &mut Chat) {
    chat.apply(MatrixEvent::Session(SessionSignal::Ready { user_id: ME.into(), device_id: "SHOTDEV".into() }));
    chat.apply(MatrixEvent::Session(SessionSignal::Connection { status: ConnStatus::Connected, online: true, detail: None }));
}

/// Stages `arg` (`<variant> [modifiers]`): `login`, `rooms [none]`, `room [view]` where view is
/// one of `info members threads media`, and the overlays `newchat newgroup join notifications`.
pub fn stage(chat: &mut Chat, arg: &str) {
    let now = pin_clock();
    let mut words = arg.split_whitespace();
    let variant = words.next().unwrap_or("rooms");
    let mods: Vec<&str> = words.collect();
    let has = |w: &str| mods.contains(&w);
    *chat = Chat::default();
    chat.identity = ME.into();
    if variant == "login" {
        chat.apply(MatrixEvent::Session(SessionSignal::SignedOut));
        return;
    }
    sign_in(chat);
    chat.apply(MatrixEvent::Rooms(rooms(now, if variant == "empty" { "none" } else { "all" })));
    match variant {
        "groups" => chat.tab = crate::state::Tab::Groups,
        "nomatch" => {
            chat.filter = "zzz".into();
            chat.probe_focus_filter = true;
        }
        "notifications" => chat.nav.toggle_root_view(View::Notifications),
        "encryption" => stage_encryption(chat, &mods),
        "newchat" => chat.open_new_dm(),
        "newgroup" => chat.open_new_group(),
        "join" => chat.open_join(),
        "room" => {
            chat.tab = crate::state::Tab::Groups;
            let id = "!crew:hs.test";
            chat.open_room(id);
            let key = RoomKey::room(id);
            if has("info") {
                chat.nav.push_room_view(View::Info, id);
            } else if has("members") {
                chat.nav.push_room_view(View::Members, id);
            } else if has("threads") {
                chat.nav.push_room_view(View::Threads, id);
            } else if has("media") {
                chat.nav.push_room_view(View::Media, id);
            }
            chat.sync_open();
            chat.out.clear();
            chat.apply(MatrixEvent::Timeline { key: key.clone(), diffs: vec![Diff::Reset(crew_timeline(now))] });
            // `top` is the shot taken after scrolling to the first row, where the original's own
            // auto-pagination has already answered "Beginning of the room."; `mid` is the scroll
            // that puts `Count me in` 60 px under the top (a content offset of 543 px).
            chat.apply(MatrixEvent::Pagination { key: key.clone(), loading: false, hit_start: has("top"), error: String::new() });
            if has("top") {
                chat.probe_offset = Some(0.0);
            } else if has("mid") {
                chat.probe_offset = Some(543.0);
            }
            if has("reply") {
                // The original gets here by hovering the last message, `⋯`, `Reply`.
                if let Some(r) = chat.timelines.get(&key).and_then(|t| t.rows.last().cloned()) {
                    chat.start_reply(&r);
                }
            }
            chat.apply(MatrixEvent::Typing { key: key.clone(), names: vec!["Linus".into()] });
            let rd = |id: &str, name: &str| ReaderVm { user_id: id.into(), display_name: name.into(), avatar_mxc: None };
            let mut readers: HashMap<String, Vec<ReaderVm>> = HashMap::new();
            readers.insert("$e9".into(), vec![rd(LINUS, "Linus")]);
            chat.apply(MatrixEvent::Readers { key, readers });
            chat.manage.members.insert(id.into(), Members { list: Some(members()), ..Members::default() });
            chat.threads.insert(id.into(), (Vec::<ThreadInfoVm>::new(), false, String::new()));
            chat.manage.meta.insert(id.into(), None);
        }
        _ => {}
    }
}

/// The encryption view in the state the original's stub homeserver reaches (an account with no
/// recovery, one device, no fingerprint) or, by a modifier, in one it cannot: `locked` (the last key
/// was refused), `ready` (unlocked, a backup connected and restored), `devices` (a fingerprint and
/// three other devices).
fn stage_encryption(chat: &mut Chat, mods: &[&str]) {
    let has = |w: &str| mods.contains(&w);
    // The game account the original names under "This device belongs to".
    chat.identity = "shots".into();
    chat.nav.toggle_root_view(View::Encryption);
    chat.enc.loaded = true;
    chat.crypto = if has("locked") {
        CryptoState::WrongKey
    } else if has("ready") {
        CryptoState::Ready
    } else {
        CryptoState::NeverSetUp
    };
    if has("ready") {
        chat.enc.backup = Some(BackupStatus { version: Some("3".into()), active: true });
        chat.enc.restore_result = Some("Restored 12 of 12 keys.".into());
    }
    let dev = |name: Option<&str>, id: &str, verified: bool, key: &str| DeviceInfo {
        device_id: id.into(),
        display_name: name.map(Into::into),
        ed25519: key.into(),
        verified,
        is_current: false,
    };
    let rich = has("devices");
    let own = dev(None, "SHOTDEV", false, if rich { "k3Jd0nQ7vT1xYpL9wE5aGm2RbHs8UcZfNiO4eKtX6hA" } else { "" });
    let others = if rich {
        vec![
            dev(Some("Phone"), "PHONE1ABCD", true, ""),
            dev(None, "LAPTOP7XYZ", false, ""),
            dev(Some("Work laptop with a very long device name"), "WORK9QRSTU", false, ""),
        ]
    } else {
        Vec::new()
    };
    chat.enc.devices = Some(Devices { own, others });
    chat.enc.devices_loading = false;
    chat.out.clear();
}

/// The picture the original's stub serves for every `mxc://hs.test/shot` (640x360: a blue ground,
/// a yellow and a red block), put into the media store as already decoded, and opened in the
/// lightbox over the pictures view.
pub fn picture(chat: &mut Chat, media: &mut crate::media::MediaStore) {
    let (w, h) = (640usize, 360usize);
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let c = if (40..240).contains(&x) && (40..160).contains(&y) {
                [231, 218, 0]
            } else if (400..600).contains(&x) && (200..320).contains(&y) {
                [197, 26, 27]
            } else {
                [47, 111, 159]
            };
            let i = (y * w + x) * 4;
            px[i..i + 3].copy_from_slice(&c);
            px[i + 3] = 255;
        }
    }
    let img = pa_matrix::media::RgbaImage { width: w as u32, height: h as u32, pixels: px };
    let key = chat.timelines.values().flat_map(|t| t.rows.iter()).find_map(|r| match &r.kind {
        pa_matrix::model::RowKind::Message { image: Some(i), .. } => Some(crate::media::image_key(i)),
        _ => None,
    });
    if let Some(key) = key {
        let _ = media.on_media(key.clone(), Ok(pa_matrix::Media::Image(std::sync::Arc::new(img))));
        chat.lightbox = Some((key, "screenshot.png".to_owned()));
    }
}
