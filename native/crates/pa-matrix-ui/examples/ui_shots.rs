//! Pictures of the Matrix window for `native/scripts/ui-compare.sh`, which sets them beside the
//! original client's (`native/tools/ui-compare/shots/matrix.mts`).
//!
//!   cargo run -p pa-matrix-ui --example ui_shots -- <out-dir> [shot ...]
//!
//! The panel is drawn by `MatrixPanel::show`, hosted as `pa-app/src/matrix_host.rs` hosts it (a left
//! docked window with `dock_panel` chrome), with the state the reference shot stages. No window is
//! opened and no homeserver is contacted.

use std::path::Path;

use pa_kit::Dock;
use pa_kit::testing::{Cut, picture, run_pictures};
use pa_matrix_model::vm::{
    EventVm, Membership, ReactionVm, ReplyVm, RoomRowVm, RowKind, SendState,
};
use pa_matrix_session::ConnStatus;
use pa_matrix_timeline::Reader;
use pa_matrix_timeline::fmt::FixedOffset;
use pa_matrix_ui::{MatrixPanel, NoPanelHost, PanelEnv};
use serde_json::{Value, json};

/// 2026-12-01 12:00 at UTC+1, the clock `shots/matrix.mts` fixes in the page.
const NOW_MS: i64 = 1_796_122_800_000;
const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

/// The window as `pa-app` opens it: the default Matrix width.
fn matrix_shot(out: &Path, name: &str, panel: MatrixPanel) -> Result<(), String> {
    matrix_shot_at(
        out,
        name,
        panel,
        pa_kit::MATRIX_DOCK.default_rem * pa_kit::tokens::REM,
    )
}

/// The window dragged to `width` px.
fn matrix_shot_at(out: &Path, name: &str, panel: MatrixPanel, width: f32) -> Result<(), String> {
    matrix_staged(out, name, panel, width, &|_, _| {})
}

/// [`matrix_shot_at`] where `stage` runs on the panel after its first frame: opening a room resets
/// the timeline, so the rows the host would feed are written once the room is open.
fn matrix_staged(
    out: &Path,
    name: &str,
    mut panel: MatrixPanel,
    width: f32,
    stage: &dyn Fn(&mut MatrixPanel, u32),
) -> Result<(), String> {
    let mut frame = 0;
    let clock = FixedOffset(60);
    // A left docked window starts at the window's edge and ends one border past its width.
    picture(out, name, Cut::LikeReferenceAt(0.0, 0.0), |ctx| {
        // The reference was taken between two blinks of the caret: hold it invisible.
        ctx.all_styles_mut(|s| s.visuals.text_cursor.stroke = egui::Stroke::NONE);
        let mut dock = Dock {
            left: Some(width),
            ..Dock::default()
        };
        let compact = dock.left_compact(1600.0);
        let env = PanelEnv {
            now_ms: NOW_MS,
            clock: &clock,
            window_visible: true,
            modal_open: false,
            host: &NoPanelHost,
            dock: Some(compact),
        };
        frame += 1;
        if frame >= 2 {
            stage(&mut panel, frame);
        }
        dock.show_left(ctx, |ui| {
            let _ = pa_kit::dock_panel(ui, "Matrix", compact, |ui| {
                let _ = panel.show(ui, &env);
            });
        });
    })
}

fn ago(ms: u64) -> u64 {
    NOW_MS as u64 - ms
}

fn row(
    id: &str,
    name: &str,
    dm: bool,
    preview: &str,
    ago_ms: u64,
    unread: u32,
    highlight: u32,
) -> RoomRowVm {
    RoomRowVm {
        room_id: id.into(),
        membership: Membership::Join,
        name: name.into(),
        is_dm: dm,
        is_invite: false,
        encrypted: false,
        joined_count: if dm { 2 } else { 4 },
        invited_count: 0,
        unread,
        highlight,
        preview: preview.into(),
        last_ts: ago(ago_ms),
        inviter_id: String::new(),
        inviter_name: String::new(),
        invite_is_direct: false,
        avatar_mxc: None,
    }
}

fn invite(id: &str, name: &str, inviter_id: &str, inviter_name: &str, direct: bool) -> RoomRowVm {
    RoomRowVm {
        membership: Membership::Invite,
        is_invite: true,
        joined_count: 1,
        inviter_id: inviter_id.into(),
        inviter_name: inviter_name.into(),
        invite_is_direct: direct,
        ..row(id, name, direct, "", HOUR, 0, 0)
    }
}

/// The rooms `shots/matrix.mts` syncs.
fn rooms() -> Vec<RoomRowVm> {
    vec![
        invite(
            "!lunch:hs.test",
            "Lunch crew",
            "@linus:hs.test",
            "Linus",
            false,
        ),
        invite(
            "!mallory:hs.test",
            "Mallory",
            "@mallory:hs.test",
            "Mallory",
            true,
        ),
        row(
            "!ada:hs.test",
            "Ada Lovelace",
            true,
            "see you at the standup",
            5 * MIN,
            2,
            0,
        ),
        row(
            "!grace:hs.test",
            "Grace Hopper",
            true,
            "Great!",
            3 * HOUR - MIN,
            0,
            0,
        ),
        row(
            "!linus:hs.test",
            "Linus",
            true,
            "Pushed the patch",
            2 * DAY,
            0,
            0,
        ),
        row(
            "!crew:hs.test",
            "Pixel Crew",
            false,
            "@Tester can you review?",
            20 * MIN,
            3,
            1,
        ),
        row(
            "!design:hs.test",
            "Design",
            false,
            "Mockups are in the folder",
            3 * DAY,
            0,
            0,
        ),
    ]
}

/// A signed-in panel, as the session leaves it after the first sync.
fn signed_in() -> MatrixPanel {
    let mut p = MatrixPanel::new();
    let _ = p.set_signed_in(true);
    p.strip.status = ConnStatus::Connected;
    p.strip.own_mxid = "@me:hs.test".into();
    p.set_docked(true);
    let _ = p.set_rooms(rooms());
    p
}

/// Where the timeline of `matrix-room-mid` is scrolled to, px.
const MID_SCROLL: f32 = 380.0;
const ME: &str = "@me:hs.test";
const ADA: &str = "@ada:hs.test";
const GRACE: &str = "@grace:hs.test";
const LINUS: &str = "@linus:hs.test";

/// A time of `shots/matrix.mts`' `at(day, h, m)`: that many days back, at that time of the day.
fn at(day: u64, h: u64, m: u64) -> u64 {
    NOW_MS as u64 - day * DAY - 12 * HOUR + h * HOUR + m * MIN
}

fn event(id: &str, sender: &str, name: &str, ts: u64, content: Value) -> EventVm {
    let formatted = content["formatted_body"].as_str().map(str::to_owned);
    EventVm {
        event_id: Some(id.into()),
        txn_id: None,
        sender: sender.into(),
        sender_name: name.into(),
        ts,
        echo: SendState::Sent,
        redacted: false,
        edited: false,
        in_thread: false,
        kind: RowKind::Message {
            msgtype: content["msgtype"].as_str().unwrap_or("m.text").into(),
            body: content["body"].as_str().unwrap_or("").into(),
            formatted,
            image: pa_matrix_model::attach::image_content_of(&content).map(Box::new),
            file: pa_matrix_model::attach::file_content_of(&content).map(Box::new),
            content,
        },
        reactions: vec![],
        reply: None,
        thread: None,
        can_edit: sender == ME,
        can_redact: sender == ME,
    }
}

fn text(id: &str, sender: &str, name: &str, ts: u64, body: &str) -> EventVm {
    event(
        id,
        sender,
        name,
        ts,
        json!({"msgtype": "m.text", "body": body}),
    )
}

/// The rows `shots/matrix.mts` syncs into Pixel Crew.
fn crew_rows() -> Vec<EventVm> {
    let ada = |id: &str, ts, body: &str| text(id, ADA, "Ada Lovelace", ts, body);
    let grace = |id: &str, ts, body: &str| text(id, GRACE, "Grace Hopper", ts, body);
    let mut plan = event(
        "$plan0001",
        LINUS,
        "Linus",
        at(0, 9, 15),
        json!({
            "msgtype": "m.text",
            "body": "Plan for today:\n- fix the login bug\n- review PRs",
            "format": "org.matrix.custom.html",
            "formatted_body": "<p><strong>Plan</strong> for today:</p><ul><li>fix the <code>login</code> bug</li><li>review PRs</li></ul>",
        }),
    );
    plan.reactions = vec![
        ReactionVm {
            key: "\u{1F44D}".into(),
            count: 2,
            mine: true,
            pending: false,
            sender_names: vec!["Ada Lovelace".into(), "Tester".into()],
        },
        ReactionVm {
            key: "\u{1F389}".into(),
            count: 1,
            mine: false,
            pending: false,
            sender_names: vec!["Grace Hopper".into()],
        },
    ];
    let mut reply = ada("$reply001", at(0, 9, 20), "Count me in");
    reply.reply = Some(ReplyVm {
        event_id: "$plan0001".into(),
        sender: LINUS.into(),
        sender_name: "Linus".into(),
        text: "Plan for today: - fix the login bug - review PRs".into(),
        missing: false,
    });
    let image = event(
        "$shot0001",
        GRACE,
        "Grace Hopper",
        at(0, 9, 30),
        json!({"msgtype": "m.image", "body": "screenshot.png", "url": "mxc://hs.test/shot",
               "info": {"w": 640, "h": 360, "mimetype": "image/png", "size": 48211}}),
    );
    let mut mine = event(
        "$mine0001",
        ME,
        "Tester",
        at(0, 9, 41),
        json!({"msgtype": "m.text", "body": "Looks good to me! \u{1F44D}"}),
    );
    mine.edited = true;
    let file = event(
        "$file0001",
        GRACE,
        "Grace Hopper",
        at(0, 10, 5),
        json!({"msgtype": "m.file", "body": "release-notes.pdf", "url": "mxc://hs.test/notes",
               "info": {"mimetype": "application/pdf", "size": 2_411_724}}),
    );
    let notice = event(
        "$note0001",
        LINUS,
        "Linus",
        at(0, 10, 30),
        json!({"msgtype": "m.notice", "body": "Deploy finished"}),
    );
    let waves = event(
        "$emot0001",
        GRACE,
        "Grace Hopper",
        at(0, 10, 31),
        json!({"msgtype": "m.emote", "body": "waves at everyone"}),
    );
    let long = event(
        "$long0001",
        ADA,
        "Ada Lovelace",
        at(0, 11, 20),
        json!({"msgtype": "m.text", "body": "The release notes are long on purpose, so that a message wraps over more than one line in a column this narrow."}),
    );
    vec![
        ada("$old00001", at(1, 18, 30), "Kicked off the release branch"),
        ada("$old00002", at(1, 18, 31), "CI is green on all targets"),
        grace("$old00003", at(1, 18, 40), "Nice, thanks for driving this"),
        plan,
        reply,
        image,
        mine,
        file,
        notice,
        waves,
        long,
        ada("$last0001", at(0, 11, 40), "@Tester can you review?"),
    ]
}

/// The Pixel Crew room open, as `shots/matrix.mts`' `matrix-room` leaves it.
fn room_open() -> MatrixPanel {
    let mut p = signed_in();
    p.open_room("!crew:hs.test");
    p
}

/// What the host feeds the open room.
fn crew_feed(p: &mut MatrixPanel, frame: u32) {
    if frame != 2 {
        return;
    }
    p.timeline_mut().set_rows(crew_rows());
    p.feed_mut().at_start = true;
    let feed = p.feed_mut();
    feed.typing = Some("Linus is typing\u{2026}".into());
    let reader = |id: &str, name: &str| Reader {
        user_id: id.into(),
        display_name: name.into(),
        avatar_mxc: None,
    };
    // The homeserver counts a sender as having read up to their own newest message.
    feed.receipts
        .insert("$note0001".into(), vec![reader(LINUS, "Linus")]);
}

/// The Pixel Crew room with one of its views on top, as the header's buttons open it.
fn room_view(view: pa_matrix_ui::nav::View) -> MatrixPanel {
    let mut p = signed_in();
    p.show_room_view("!crew:hs.test", view);
    p
}

fn members_of_crew() -> Vec<pa_matrix_ui::members::MemberVm> {
    let m = |id: &str, name: &str| pa_matrix_ui::members::MemberVm {
        user_id: id.into(),
        display_name: name.into(),
        avatar_mxc: None,
        invited: false,
    };
    vec![
        m(ADA, "Ada Lovelace"),
        m(GRACE, "Grace Hopper"),
        m(LINUS, "Linus"),
        m(ME, "Tester"),
    ]
}

/// A host with one picture loaded.
struct OnePicture(egui::TextureId);

impl pa_matrix_timeline::TimelineHost for OnePicture {
    fn picture(&self, _: &str) -> pa_matrix_timeline::MediaState {
        pa_matrix_timeline::MediaState::Ready {
            texture: self.0,
            size: [640, 360],
        }
    }
    fn file(&self, _: &str) -> pa_matrix_timeline::FileState {
        pa_matrix_timeline::FileState::Idle
    }
    fn avatar(&self, _: &str, _: Option<&str>) -> Option<egui::TextureId> {
        None
    }
    fn avatar_mxc(&self, _: &str) -> Option<String> {
        None
    }
}

/// The picture the reference's homeserver draws for `mxc://hs.test/shot`: 640x360 of blue with a
/// yellow and a red rectangle.
fn shot_picture() -> egui::ColorImage {
    let mut img = egui::ColorImage::filled([640, 360], egui::Color32::from_rgb(0x2f, 0x6f, 0x9f));
    let mut fill = |x0: usize, y0: usize, c: egui::Color32| {
        for y in y0..y0 + 120 {
            for x in x0..x0 + 200 {
                img.pixels[y * 640 + x] = c;
            }
        }
    };
    fill(40, 40, egui::Color32::from_rgb(0xe7, 0xda, 0x00));
    fill(400, 200, egui::Color32::from_rgb(0xc5, 0x1a, 0x1b));
    img
}

/// The full-size viewer over the whole window, as the timeline draws it for a picture opened
/// from the media overview.
fn lightbox_shot(out: &Path, name: &str) -> Result<(), String> {
    let mut state = pa_matrix_timeline::TimelineState::new();
    state.open_lightbox(Box::new(pa_matrix_model::attach::ImageContent {
        body: "screenshot.png".into(),
        mimetype: "image/png".into(),
        size: 48_211.0,
        w: Some(640.0),
        h: Some(360.0),
        url: Some("mxc://hs.test/shot".into()),
        file: None,
    }));
    let clock = FixedOffset(60);
    let receipts = std::collections::HashMap::new();
    let mut texture: Option<egui::TextureHandle> = None;
    picture(out, name, Cut::LikeReferenceAt(0.0, 0.0), |ctx| {
        let t = texture.get_or_insert_with(|| {
            ctx.load_texture("shot", shot_picture(), egui::TextureOptions::LINEAR)
        });
        let host = OnePicture(t.id());
        let tctx = pa_matrix_timeline::TimelineCtx {
            own_user: "@me:hs.test",
            in_thread: false,
            now_ms: NOW_MS,
            clock: &clock,
            loading: false,
            at_start: true,
            error: "",
            warning: None,
            receipts: &receipts,
            typing: None,
            composer_usable: true,
            window_visible: true,
            host: &host,
        };
        let _ = pa_matrix_timeline::TimelineView::show_overlays(ctx, &mut state, &tctx);
    })
}

fn main() {
    run_pictures(&mut [
        ("matrix-lightbox", &mut |out, name| lightbox_shot(out, name)),
        ("matrix-reply", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_open(),
                26.0 * pa_kit::tokens::REM,
                &|p, frame| {
                    crew_feed(p, frame);
                    if frame == 2 {
                        p.composer_mut()
                            .start_reply(pa_matrix_timeline::composer::ReplyTarget {
                                event_id: "$last0001".into(),
                                name: "Ada Lovelace".into(),
                                body: "@Tester can you review?".into(),
                            });
                    }
                },
            )
        }),
        ("matrix-info", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_view(pa_matrix_ui::nav::View::Info),
                20.0 * pa_kit::tokens::REM * 1.3,
                &|p, frame| {
                    if frame == 2 {
                        p.set_room_meta(
                            "!crew:hs.test",
                            Some(pa_matrix_ui::ops::RoomMeta {
                                topic: None,
                                history: None,
                            }),
                        );
                    }
                },
            )
        }),
        ("matrix-members", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_view(pa_matrix_ui::nav::View::Members),
                20.0 * pa_kit::tokens::REM * 1.3,
                &|p, frame| {
                    if frame == 2 {
                        p.members_loaded("!crew:hs.test", Ok(members_of_crew()));
                    }
                },
            )
        }),
        ("matrix-threads", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_view(pa_matrix_ui::nav::View::Threads),
                20.0 * pa_kit::tokens::REM * 1.3,
                &|p, frame| {
                    if frame == 2 {
                        p.set_threads(Vec::new(), false, "");
                    }
                },
            )
        }),
        ("matrix-media", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_view(pa_matrix_ui::nav::View::Media),
                20.0 * pa_kit::tokens::REM * 1.3,
                &|p, frame| {
                    crew_feed(p, frame);
                    // The homeserver has older messages (the fake answers a page with no end).
                    p.feed_mut().at_start = false;
                },
            )
        }),
        ("matrix-login", &mut |out, name| {
            matrix_shot(out, name, MatrixPanel::new())
        }),
        ("matrix-rooms", &mut |out, name| {
            matrix_shot(out, name, signed_in())
        }),
        ("matrix-groups", &mut |out, name| {
            let mut p = signed_in();
            p.set_tab(pa_matrix_ui::model::Tab::Groups);
            matrix_shot(out, name, p)
        }),
        ("matrix-rooms-compact", &mut |out, name| {
            matrix_shot_at(out, name, signed_in(), 20.0 * pa_kit::tokens::REM)
        }),
        ("matrix-room", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_open(),
                26.0 * pa_kit::tokens::REM,
                &crew_feed,
            )
        }),
        ("matrix-room-top", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_open(),
                26.0 * pa_kit::tokens::REM,
                &|p, frame| {
                    crew_feed(p, frame);
                    p.timeline_mut().scroll_to(0.0);
                },
            )
        }),
        ("matrix-room-mid", &mut |out, name| {
            matrix_staged(
                out,
                name,
                room_open(),
                26.0 * pa_kit::tokens::REM,
                &|p, frame| {
                    crew_feed(p, frame);
                    // `Count me in` 60 px under the top of the timeline.
                    p.timeline_mut().scroll_to(MID_SCROLL);
                },
            )
        }),
        ("matrix-notifications", &mut |out, name| {
            let mut p = signed_in();
            p.show_view(pa_matrix_ui::nav::View::Notifications);
            matrix_shot(out, name, p)
        }),
        ("matrix-newchat", &mut |out, name| {
            let mut p = signed_in();
            p.show_view(pa_matrix_ui::nav::View::NewDm);
            matrix_shot(out, name, p)
        }),
        ("matrix-newgroup", &mut |out, name| {
            let mut p = signed_in();
            p.show_view(pa_matrix_ui::nav::View::NewGroup);
            matrix_shot(out, name, p)
        }),
        ("matrix-join", &mut |out, name| {
            let mut p = signed_in();
            p.show_view(pa_matrix_ui::nav::View::Join);
            matrix_shot(out, name, p)
        }),
        ("matrix-rooms-empty", &mut |out, name| {
            let mut p = signed_in();
            let _ = p.set_rooms(Vec::new());
            matrix_shot(out, name, p)
        }),
        ("matrix-rooms-nomatch", &mut |out, name| {
            let mut p = signed_in();
            p.set_filter("zzz");
            matrix_shot(out, name, p)
        }),
    ]);
}
