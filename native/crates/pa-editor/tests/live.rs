#![allow(clippy::print_stderr, missing_docs)]
//! Acceptance 3, against an isolated server (MOCK=8) on port 2733: the editor's save, copy,
//! delete and reset against the real routes, with the server's refusal reasons verbatim, and the
//! art coming back through the real room messages and sheet fetches.
//!
//! One test: the server is one process and the steps depend on each other.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pa_assets::{ArtStore, AssetBridge, FetchConfig, SharedWaits};
use pa_editor::catalog::Catalog;
use pa_editor::{Category, Editor, Intent};
use pa_net::auth::{self, SignInResult};
use pa_net::{
    Http, JoinOptions, Origin, RoomSession, SessionConfig, SessionEvent, SessionHandle,
    SharedToken, routes, tls,
};
use pa_shared::templates::{TemplateData, TemplateStore};
use pa_wire::ServerMsg;
use serde_json::Value;

const PORT: u16 = 2733;
const ADMIN_TOKEN: &str = "nativetest12";
const PASSWORD: &str = "nativepass-12345";

struct Server(Option<std::process::Child>);

impl Server {
    async fn start() -> Server {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let data = repo.join(format!("native/target/test-data/{PORT}"));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let child = std::process::Command::new("node")
            .args(["--import", "tsx", "src/index.ts"])
            .current_dir(repo.join("server"))
            .env("PIXEL_STREAM_PORT", PORT.to_string())
            .env("PIXEL_STREAM_HOST", "127.0.0.1")
            .env("PIXEL_STREAM_DATA_DIR", &data)
            .env("PIXEL_ADMIN_TOKEN", ADMIN_TOKEN)
            .env("MOCK", "8")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("start the server (node, tsx)");
        let s = Server(Some(child));
        for _ in 0..600 {
            if tokio::net::TcpStream::connect(("127.0.0.1", PORT))
                .await
                .is_ok()
            {
                tokio::time::sleep(Duration::from_millis(500)).await;
                return s;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the isolated server did not come up on {PORT}");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// What the room told us about art, as pa-app would keep it.
#[derive(Default)]
struct Told {
    characters: Option<Value>,
    pets: Option<Value>,
    avatars: Vec<(String, Value)>,
}

struct World {
    art: ArtStore,
    told: Arc<Mutex<Told>>,
}

impl World {
    /// The templates and the bundled ids from the latest messages.
    fn snapshot(&self) -> (TemplateStore, HashSet<String>, Option<String>) {
        let t = self.told.lock().unwrap();
        let mut ts = TemplateStore::new();
        let mut bundled = HashSet::new();
        let mut list = Vec::new();
        if let Some(v) = &t.characters {
            for c in v["characters"].as_array().into_iter().flatten() {
                list.push((
                    c["id"].as_str().unwrap().to_owned(),
                    TemplateData::from_wire(&c["data"]),
                ));
            }
            bundled = v["bundledIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect();
        }
        let mut mine = None;
        for (id, v) in &t.avatars {
            ts_upsert(&mut list, id, TemplateData::from_wire(v));
            mine = Some(id.clone());
        }
        ts.set_character_templates(list);
        if let Some(p) = &t.pets {
            let d = |k: &str| {
                p[k].as_array()
                    .into_iter()
                    .flatten()
                    .map(TemplateData::from_wire)
                    .collect::<Vec<_>>()
            };
            ts.set_pet_templates(d("dogs"), d("cats"), d("birds"));
        }
        (ts, bundled, mine)
    }
}

fn ts_upsert(list: &mut Vec<(String, TemplateData)>, id: &str, d: TemplateData) {
    match list.iter_mut().find(|(i, _)| i == id) {
        Some(s) => s.1 = d,
        None => list.push((id.to_owned(), d)),
    }
}

fn http_with(token: &SharedToken) -> Http {
    Http::new(
        Origin::parse(&format!("http://127.0.0.1:{PORT}")).unwrap(),
        tls::tofu_client_config(&tls::TrustStore::default()),
        Arc::new(token.clone()),
    )
}

/// Runs an editor intent against the real routes, as pa-app would; returns the editor's answer.
async fn execute(http: &Http, handle: &SessionHandle, i: Intent) -> Option<Result<(), String>> {
    match i {
        Intent::SaveAsset {
            asset_type,
            name,
            png,
            header,
            quiet,
        } => {
            let r = routes::art::save_asset(http, &asset_type, &name, png, &header).await;
            let r = r.map_err(|e| e.message_or("could not reach the server"));
            (!quiet).then_some(r)
        }
        Intent::SaveAvatar { png, header, quiet } => {
            let r = routes::art::save_avatar(http, png, &header).await;
            let r = r.map_err(|e| e.message_or("could not reach the server"));
            (!quiet).then_some(r)
        }
        Intent::Send(m) => {
            handle.send(m);
            None
        }
        other => panic!("unexpected intent {other:?}"),
    }
}

async fn until<F: FnMut() -> bool>(what: &str, mut f: F) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn pixel(world: &World, id: &str, x: usize, y: usize) -> Option<[u8; 4]> {
    let cat_world = world.snapshot();
    let cat = Catalog {
        art: &world.art,
        templates: &cat_world.0,
        bundled_ids: &cat_world.1,
        my_avatar_id: cat_world.2.as_deref(),
        assets_admin: true,
        viewer_name: None,
    };
    cat.template(id)?.work.down.first()?.get(x, y)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_save_refuse_copy_delete_reset_and_the_avatar_routes() {
    let _server = Server::start().await;
    let token = SharedToken::new();
    let http = http_with(&token);
    let t = match auth::register(&http, "EdLive", PASSWORD, ADMIN_TOKEN)
        .await
        .unwrap()
    {
        SignInResult::Token(t) => t,
        other => panic!("{other:?}"),
    };
    token.set(Some(t));

    // join and keep the art messages the way pa-app does
    let art = ArtStore::new();
    let waits = SharedWaits::new();
    let bridge = AssetBridge::new(
        art.clone(),
        waits,
        pa_assets::ArtNet {
            http: http.clone(),
            handle: tokio::runtime::Handle::current(),
            cfg: FetchConfig::default(),
            notify: Arc::new(|_| {}),
        },
    );
    let told = Arc::new(Mutex::new(Told::default()));
    let (handle, mut rx) = RoomSession::connect_with(
        &http,
        JoinOptions {
            zone: "uponu".into(),
            arrive: false,
            password: None,
        },
        SessionConfig::default(),
    );
    let sink = told.clone();
    tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            if let SessionEvent::Message(msg) = ev {
                bridge.on_message(&msg);
                let mut t = sink.lock().unwrap();
                match &msg {
                    ServerMsg::CharacterSpritesLoaded(v) => t.characters = Some(v.clone()),
                    ServerMsg::PetSpritesLoaded(v) => t.pets = Some(v.clone()),
                    ServerMsg::PlayerAvatar(v) => {
                        let id = v["id"].as_str().unwrap_or_default().to_owned();
                        t.avatars.retain(|(i, _)| *i != id);
                        t.avatars.push((id, v.clone()));
                    }
                    _ => {}
                }
            }
        }
    });
    let world = World {
        art: art.clone(),
        told: told.clone(),
    };
    until("the gallery and its sheets", || {
        pixel(&world, "char_0", 0, 0).is_some() && pixel(&world, "dog_0", 0, 0).is_some()
    })
    .await;
    let original = pixel(&world, "char_0", 3, 5).unwrap();
    let ctx = pa_kit::testing::context();

    // ---- save: paint a pixel in char_0 and save it through the real route ----------------------------
    let mark = [12u8, 200, 99, 255];
    let intents = {
        let (ts, bundled, mine) = world.snapshot();
        let cat = Catalog {
            art: &world.art,
            templates: &ts,
            bundled_ids: &bundled,
            my_avatar_id: mine.as_deref(),
            assets_admin: true,
            viewer_name: None,
        };
        let mut ed =
            Editor::open(Category::Character, Some("char_0"), &cat).expect("char_0 has art");
        ed.session.color = mark;
        assert!(ed.session.apply_tool(3, 5));
        let mut intents = ed.request_save();
        assert_eq!(intents.len(), 1, "{:?}", ed.status_text());
        let i = intents.remove(0);
        match &i {
            Intent::SaveAsset {
                asset_type,
                name,
                header,
                ..
            } => {
                assert_eq!(
                    (asset_type.as_str(), name.as_str()),
                    ("character", "char_0")
                );
                assert!(header.starts_with("{\"name\":"), "{header}");
            }
            other => panic!("{other:?}"),
        }
        let answer = execute(&http, &handle, i)
            .await
            .expect("the editor waits for this one");
        assert_eq!(answer, Ok(()), "the server accepted the sheet");
        ed.save_finished(answer);
        let mut frame = ctx.run_ui(Default::default(), |ui| {
            ed.show(ui.ctx(), &cat);
        });
        frame.textures_delta.clear();
        assert!(!ed.session.dirty, "dirty clears on success");
        intents
    };
    assert!(intents.is_empty());
    until("the saved art to come back", || {
        pixel(&world, "char_0", 3, 5) == Some(mark)
    })
    .await;

    // ---- a refusal is the server's own sentence ------------------------------------------------------
    {
        let (ts, bundled, mine) = world.snapshot();
        let cat = Catalog {
            art: &world.art,
            templates: &ts,
            bundled_ids: &bundled,
            my_avatar_id: mine.as_deref(),
            assets_admin: true,
            viewer_name: None,
        };
        let mut ed = Editor::open(Category::Character, Some("char_0"), &cat).unwrap();
        ed.session.spec.tracks[0].frames += 1; // the spec no longer adds up to the sheet
        ed.session.dirty = true;
        let i = ed.request_save().remove(0);
        let answer = execute(&http, &handle, i).await.unwrap();
        assert_eq!(answer, Err("invalid name, spec or pet config".to_owned()));
        ed.save_finished(answer);
        let mut frame = ctx.run_ui(Default::default(), |ui| {
            ed.show(ui.ctx(), &cat);
        });
        frame.textures_delta.clear();
        assert_eq!(
            ed.status_text(),
            Some("Not saved: invalid name, spec or pet config")
        );
        assert!(ed.session.dirty, "a refused save leaves dirty set");
    }

    // ---- copy: the next free id, the same pixels -----------------------------------------------------
    let new_id = {
        let (ts, bundled, mine) = world.snapshot();
        let cat = Catalog {
            art: &world.art,
            templates: &ts,
            bundled_ids: &bundled,
            my_avatar_id: mine.as_deref(),
            assets_admin: true,
            viewer_name: None,
        };
        let existing: Vec<String> = ts
            .character_templates()
            .unwrap()
            .iter()
            .map(|(i, _)| i.clone())
            .collect();
        let want = pa_editor::model::new_char_id(&existing);
        let i = pa_editor::blocks::copy_intent(&cat, "char_0").expect("char_0 has art");
        match &i {
            Intent::SaveAsset { name, quiet, .. } => {
                assert_eq!((name.as_str(), *quiet), (want.as_str(), true))
            }
            other => panic!("{other:?}"),
        }
        assert!(execute(&http, &handle, i).await.is_none());
        want
    };
    until("the copy to appear", || {
        pixel(&world, &new_id, 3, 5) == Some(mark)
    })
    .await;
    assert!(
        {
            world.told.lock().unwrap().characters.as_ref().unwrap()["bundledIds"]
                .as_array()
                .unwrap()
                .iter()
                .all(|b| b != new_id.as_str())
        },
        "a copy is a custom skin"
    );

    // ---- delete the copy and reset char_0 ------------------------------------------------------------
    execute(
        &http,
        &handle,
        Intent::Send(pa_net::ClientMsg::DeleteAsset {
            asset_type: "character".into(),
            name: new_id.clone(),
        }),
    )
    .await;
    until("the copy to go", || {
        let t = world.told.lock().unwrap();
        !t.characters.as_ref().unwrap()["characters"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == new_id.as_str())
    })
    .await;
    execute(
        &http,
        &handle,
        Intent::Send(pa_net::ClientMsg::DeleteAsset {
            asset_type: "character".into(),
            name: "char_0".into(),
        }),
    )
    .await;
    until("the bundled art to return", || {
        pixel(&world, "char_0", 3, 5) == Some(original)
    })
    .await;

    // ---- a pet: paint, save, reset ---------------------------------------------------------------------
    let pet_original = pixel(&world, "dog_0", 4, 4).unwrap();
    {
        let (ts, bundled, mine) = world.snapshot();
        let cat = Catalog {
            art: &world.art,
            templates: &ts,
            bundled_ids: &bundled,
            my_avatar_id: mine.as_deref(),
            assets_admin: true,
            viewer_name: None,
        };
        let mut ed = Editor::open(Category::Pet, Some("dog_0"), &cat).expect("dog_0");
        ed.session.color = mark;
        assert!(ed.session.apply_tool(4, 4));
        ed.session.apply_pet_config(
            true,
            "20",
            "40",
            "2",
            pa_shared::spec::PetBehaviors {
                rest: true,
                chase: false,
                flee: true,
                feed_drink: true,
                talk: true,
            },
        );
        let i = ed.request_save().remove(0);
        match &i {
            Intent::SaveAsset {
                asset_type,
                name,
                header,
                ..
            } => {
                assert_eq!((asset_type.as_str(), name.as_str()), ("pet", "dog_0"));
                assert!(header.contains("\"petConfig\":{\"active\":true,\"minSec\":20,\"maxSec\":40,\"maxConcurrent\":2"), "{header}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(execute(&http, &handle, i).await.unwrap(), Ok(()));
    }
    until("the pet art to come back", || {
        pixel(&world, "dog_0", 4, 4) == Some(mark)
    })
    .await;
    execute(
        &http,
        &handle,
        Intent::Send(pa_net::ClientMsg::DeleteAsset {
            asset_type: "pet".into(),
            name: "dog_0".into(),
        }),
    )
    .await;
    until("the pet to be reset", || {
        pixel(&world, "dog_0", 4, 4) == Some(pet_original)
    })
    .await;

    // ---- the viewer's own avatar: POST /art/avatar, avatarFromTemplate, avatarToTemplate ---------------
    until("the own avatar to be announced", || {
        !world.told.lock().unwrap().avatars.is_empty()
    })
    .await;
    let my_id = world.snapshot().2.expect("an avatar");
    assert!(my_id.starts_with("pa:"));
    until("the own avatar's sheet", || {
        pixel(&world, &my_id, 0, 0).is_some()
    })
    .await;
    let url_before = || world.art.sheet_info(&my_id).and_then(|i| i.url);
    let before = url_before();
    {
        let (ts, bundled, mine) = world.snapshot();
        let cat = Catalog {
            art: &world.art,
            templates: &ts,
            bundled_ids: &bundled,
            my_avatar_id: mine.as_deref(),
            assets_admin: true,
            viewer_name: Some("EdLive"),
        };
        let mut ed = Editor::open(Category::Avatar, Some(&my_id), &cat).expect("the own avatar");
        ed.session.set_name("Mine");
        ed.session.color = [1, 2, 3, 255];
        assert!(ed.session.apply_tool(0, 0));
        let i = ed.request_save().remove(0);
        assert!(matches!(i, Intent::SaveAvatar { quiet: false, .. }));
        assert_eq!(execute(&http, &handle, i).await.unwrap(), Ok(()));
    }
    until("the avatar to change", || {
        pixel(&world, &my_id, 0, 0) == Some([1, 2, 3, 255])
    })
    .await;
    assert_ne!(url_before(), before, "the URL carries the new content hash");
    // save as template (admin): the stored avatar row is copied under the next char_<max+1>
    let max = world
        .snapshot()
        .0
        .character_templates()
        .unwrap()
        .iter()
        .filter_map(|(i, _)| i.strip_prefix("char_")?.parse::<u32>().ok())
        .max()
        .unwrap();
    execute(
        &http,
        &handle,
        Intent::Send(pa_net::ClientMsg::AvatarToTemplate("T1".into())),
    )
    .await;
    let tid = format!("char_{}", max + 1);
    until("the template to appear with the avatar's pixels", || {
        pixel(&world, &tid, 0, 0) == Some([1, 2, 3, 255])
    })
    .await;
    // start from a template: the avatar becomes a copy of char_1
    execute(
        &http,
        &handle,
        Intent::Send(pa_net::ClientMsg::AvatarFromTemplate("char_1".into())),
    )
    .await;
    // The unchanged server answers avatarFromTemplate with a playerAvatar whose sheet is a JSON number
    // array (`data.png.data`, a Buffer put through a JSON round trip) instead of a URL: a server defect
    // (OPEN.md OPEN-ED-1). The message does arrive and its bytes ARE char_1's sheet, which is what is
    // asserted here; showing it needs the bytes decoded by whoever applies the message.
    until("the template's avatar to be announced", || {
        world
            .told
            .lock()
            .unwrap()
            .avatars
            .iter()
            .any(|(_, v)| v["data"]["png"]["data"].is_array())
    })
    .await;
    let want = pixel(&world, "char_1", 3, 3).unwrap();
    {
        let t = world.told.lock().unwrap();
        let v = &t.avatars.iter().find(|(i, _)| *i == my_id).unwrap().1;
        let bytes: Vec<u8> = v["data"]["png"]["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_u64().unwrap() as u8)
            .collect();
        let img = pa_media::png::decode_png(&bytes, Default::default())
            .expect("the announced bytes are a PNG");
        let (fw, fh) = (16usize, 32usize);
        let f = pa_editor::sprite::Frame::from_image(&img, 0, 0, fw, fh);
        assert_eq!(f.get(3, 3), Some(want), "the announced sheet is char_1's");
    }
    // a pa: id is refused silently
    execute(
        &http,
        &handle,
        Intent::Send(pa_net::ClientMsg::AvatarFromTemplate(my_id.clone())),
    )
    .await;
    drop(handle);
    eprintln!("live round trip ok: saved, refused, copied, deleted, reset, pet, avatar");
}
