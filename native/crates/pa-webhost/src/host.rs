//! The process around a [`Session`]: the local socket to the host, the window, the webview and
//! the custom protocol. All the judgement is in `session.rs` and `assets.rs`; this file moves
//! bytes between them and the toolkit, which is why it is the part only CI can exercise (it needs
//! a window).

use crate::assets::{self, ORIGIN, Route, SCHEME};
use crate::ipc::{self, Part, Parts, HelperMsg, HostMsg, PageMsg, ReadError};
use crate::romcache;
use crate::session::{Action, Session};
use crate::{Args, Kind};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, Stream, ToFsName, ToNsName, prelude::*,
};
use std::collections::HashMap;
use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
#[cfg(target_os = "linux")]
use tao::platform::unix::WindowExtUnix as _;
use tao::window::{Fullscreen, WindowBuilder};
use wry::http::{Request, Response, StatusCode};
use wry::{NewWindowResponse, RequestAsyncResponder, WebViewBuilder};
#[cfg(target_os = "linux")]
use wry::{WebViewBuilderExtUnix as _, WebViewExtUnix as _};

/// Events delivered to the loop from other threads.
#[derive(Debug)]
enum UserEvent {
    Host(HostMsg),
    HostGone,
    Page(PageMsg),
}

/// Exit codes.
pub const EXIT_OK: u8 = 0;
/// The socket to the host could not be opened.
pub const EXIT_NO_HOST: u8 = 3;
/// The window or the webview could not be created.
pub const EXIT_NO_WEBVIEW: u8 = 4;

/// Resolves the `--socket` value: a name containing a path separator is a file, anything else is
/// a namespaced name (an abstract socket on Linux, `/tmp`-based elsewhere).
pub fn connect(name: &str) -> std::io::Result<Stream> {
    if name.contains('/') || name.contains('\\') {
        Stream::connect(name.to_owned().to_fs_name::<GenericFilePath>()?)
    } else {
        Stream::connect(name.to_owned().to_ns_name::<GenericNamespaced>()?)
    }
}

/// Waiting page requests; `Some(path)` marks a `HEAD /rom/<file>` probe, whose body is kept for the
/// EmulatorJS `GET` that follows instead of being thrown away ([`romcache`]).
type Pending = Arc<Mutex<HashMap<u64, (RequestAsyncResponder, Option<String>)>>>;
/// One stream shared by the reader thread and every writer; the mutex keeps a frame whole.
#[derive(Clone)]
struct Writer {
    stream: Arc<Stream>,
    lock: Arc<Mutex<()>>,
}

fn send_host(w: &Writer, m: &HelperMsg) {
    if let Ok(_g) = w.lock.lock()
        && ipc::write_frame(&mut &*w.stream, m).is_err()
    {
        tracing_stderr("could not write to the host");
    }
}

fn tracing_stderr(msg: &str) {
    let _ = writeln!(std::io::stderr(), "pixel-webhost: {msg}");
}

fn text_response(status: StatusCode, body: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(body.as_bytes().to_vec())
        .expect("static response")
}

fn bytes_response(status: u16, mime: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    let status = StatusCode::from_u16(status)
        .ok()
        .filter(|s| s.as_u16() >= 200)
        .unwrap_or(StatusCode::BAD_GATEWAY);
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(body)
        .expect("static response")
}

/// Where the EmulatorJS engine lives: `PIXEL_WEBHOST_EMULATORJS`, else `resources/emulatorjs`
/// next to the executable. It is not compiled in (it is downloaded, not committed).
fn engine_root() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("PIXEL_WEBHOST_EMULATORJS") {
        return Some(p.into());
    }
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("resources").join("emulatorjs"))
}

fn handle_request(
    kind: Kind,
    next_id: &AtomicU64,
    pending: &Pending,
    writer: &Writer,
    request: Request<Vec<u8>>,
    responder: RequestAsyncResponder,
) {
    let head = request.method() == wry::http::Method::HEAD;
    if request.method() != wry::http::Method::GET && !head {
        responder.respond(text_response(StatusCode::METHOD_NOT_ALLOWED, "GET only"));
        return;
    }
    let uri = request.uri();
    let path = match uri.query() {
        Some(q) => format!("{}?{q}", uri.path()),
        None => uri.path().to_owned(),
    };
    let route = assets::route(kind, &path);
    let is_rom = path.starts_with("/rom/");
    if head && !(is_rom && matches!(route, Route::Host(_))) {
        responder.respond(text_response(StatusCode::METHOD_NOT_ALLOWED, "GET only"));
        return;
    }
    match route {
        Route::Index(html) => responder.respond(bytes_response(
            200,
            "text/html; charset=utf-8",
            html.as_bytes().to_vec(),
        )),
        Route::Asset { mime, bytes } => {
            responder.respond(bytes_response(200, mime, bytes.to_vec()))
        }
        Route::NotFound => responder.respond(text_response(StatusCode::NOT_FOUND, "not found")),
        Route::Refused => responder.respond(text_response(StatusCode::BAD_REQUEST, "refused")),
        Route::Host(path) => {
            // One download per ROM: a kept probe answer serves its GET, and a repeated HEAD.
            if is_rom && let Ok(mut c) = romcache::CACHE.lock() {
                if head && let Some(st) = c.status_of(&path) {
                    responder.respond(bytes_response(st, "application/octet-stream", Vec::new()));
                    return;
                }
                if !head && let Some((st, body)) = c.take(&path) {
                    responder.respond(bytes_response(st, assets::mime_for(&path), body));
                    return;
                }
            }
            let id = next_id.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut p) = pending.lock() {
                p.insert(id, (responder, (is_rom && head).then(|| path.clone())));
            }
            send_host(writer, &HelperMsg::ContentRequest { id, path });
        }
        Route::Engine(rest) => {
            // Disk reads can be tens of megabytes (a core): never on the thread the window runs on.
            std::thread::spawn(move || {
                let root = engine_root();
                let res = root
                    .map(|r| r.join(&rest))
                    .and_then(|p| std::fs::read(&p).ok().map(|b| (p, b)));
                match res {
                    Some((p, bytes)) => {
                        let mime = assets::mime_for(&p.to_string_lossy());
                        responder.respond(bytes_response(200, mime, bytes));
                    }
                    None => {
                        responder.respond(text_response(StatusCode::NOT_FOUND, "not installed"))
                    }
                }
            });
        }
    }
}

/// The reader thread: frames from the host become loop events, `Content` answers a pending
/// request directly. A frame that is not a message is skipped; a stream that is broken ends it.
fn spawn_reader(
    recv: Arc<Stream>,
    pending: Pending,
    proxy: tao::event_loop::EventLoopProxy<UserEvent>,
) {
    std::thread::spawn(move || {
        let mut parts = Parts::default();
        loop {
            match ipc::read_frame::<HostMsg, _>(&mut &*recv) {
                Ok(Ok(HostMsg::Content {
                    id,
                    status,
                    body_b64,
                    path,
                    more,
                })) => {
                    let live = pending.lock().is_ok_and(|p| p.contains_key(&id));
                    match parts.push(id, &body_b64, more, live) {
                        Part::Wait => {}
                        Part::Done(body) => {
                            let responder = pending.lock().ok().and_then(|mut p| p.remove(&id));
                            if let Some((r, probe)) = responder {
                                match body {
                                    Some(b) if probe.is_some() => {
                                        if let Ok(mut c) = romcache::CACHE.lock() {
                                            c.keep(probe.as_deref().unwrap_or_default(), status, b);
                                        }
                                        r.respond(bytes_response(status, "application/octet-stream", Vec::new()))
                                    }
                                    Some(b) => {
                                        r.respond(bytes_response(status, assets::mime_for(&path), b))
                                    }
                                    None => r
                                        .respond(text_response(StatusCode::BAD_GATEWAY, "bad body")),
                                }
                            }
                        }
                    }
                }
                Ok(Ok(m)) => {
                    if matches!(m, HostMsg::Close | HostMsg::Open { .. })
                        && let Ok(mut c) = romcache::CACHE.lock()
                    {
                        c.clear();
                    }
                    if proxy.send_event(UserEvent::Host(m)).is_err() {
                        return;
                    }
                }
                Ok(Err(e)) => tracing_stderr(&format!("skipped a frame: {e}")),
                Err(ReadError::Closed) | Err(ReadError::TooLong(_)) | Err(ReadError::Io(_)) => {
                    let _ = proxy.send_event(UserEvent::HostGone);
                    return;
                }
            }
        }
    });
}

/// Runs the helper to completion. Never returns normally: the event loop owns the process.
pub fn run(args: Args) -> std::process::ExitCode {
    let stream = match connect(&args.socket) {
        Ok(s) => s,
        Err(e) => {
            tracing_stderr(&format!("cannot connect to {:?}: {e}", args.socket));
            return std::process::ExitCode::from(EXIT_NO_HOST);
        }
    };
    let stream = Arc::new(stream);
    let writer = Writer {
        stream: stream.clone(),
        lock: Arc::new(Mutex::new(())),
    };
    let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
    let next_id = Arc::new(AtomicU64::new(1));

    // GTK aborts the process when there is no display; say why instead, and tell the host.
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        send_host(
            &writer,
            &HelperMsg::Error {
                message: "no display is available for the web helper".into(),
            },
        );
        send_host(&writer, &HelperMsg::Closed);
        return std::process::ExitCode::from(EXIT_NO_WEBVIEW);
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    spawn_reader(stream, pending.clone(), proxy.clone());

    let (title, size) = match args.kind {
        Kind::Cabinet => ("Arcade", LogicalSize::new(1024.0, 704.0)),
        Kind::Iframe => ("Page", LogicalSize::new(1280.0, 800.0)),
    };
    let window = match WindowBuilder::new()
        .with_title(title)
        .with_inner_size(size)
        .with_visible(false)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            send_host(
                &writer,
                &HelperMsg::Error {
                    message: format!("cannot create the window: {e}"),
                },
            );
            send_host(&writer, &HelperMsg::Closed);
            return std::process::ExitCode::from(EXIT_NO_WEBVIEW);
        }
    };

    let page_proxy = proxy.clone();
    let proto_writer = writer.clone();
    let proto_pending = pending.clone();
    let proto_next = next_id.clone();
    let kind = args.kind;
    let builder = WebViewBuilder::new()
        .with_asynchronous_custom_protocol(SCHEME.to_owned(), move |_id, request, responder| {
            handle_request(kind, &proto_next, &proto_pending, &proto_writer, request, responder);
        })
        .with_url(format!("{ORIGIN}/"))
        .with_ipc_handler(move |req| {
            // Bounded before it is parsed; an unknown shape is dropped, never an error.
            let body = req.body();
            if body.len() > ipc::MAX_FRAME {
                return;
            }
            if let Ok(m) = serde_json::from_str::<PageMsg>(body) {
                let _ = page_proxy.send_event(UserEvent::Page(m));
            }
        })
        // Nothing may navigate the helper's own page away from the pages it serves; the iframe
        // inside it is not a top-level navigation and is not affected.
        .with_navigation_handler(|url| url.starts_with(ORIGIN) || url == "about:blank")
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_devtools(false)
        // No profile: no OPFS growth, no local save store, nothing outlives the process (the
        // server row is the only save source, arcade.md 5.2).
        .with_incognito(true)
        .with_autoplay(true)
        .with_clipboard(false);

    #[cfg(target_os = "linux")]
    let webview = match window.default_vbox() {
        Some(vbox) => builder.build_gtk(vbox),
        None => Err(wry::Error::MessageSender),
    };
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window);

    let webview = match webview {
        Ok(w) => w,
        Err(e) => {
            send_host(
                &writer,
                &HelperMsg::Error {
                    message: format!("cannot create the web view: {e}"),
                },
            );
            send_host(&writer, &HelperMsg::Closed);
            return std::process::ExitCode::from(EXIT_NO_WEBVIEW);
        }
    };

    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::{SettingsExt as _, WebViewExt as _};
        if let Some(settings) = webview.webview().settings() {
            // The IPX transport is WebRTC data channels (HumbleNet); WebKitGTK ships it off in
            // some builds. No camera or microphone is ever asked for.
            settings.set_enable_webrtc(true);
            settings.set_media_playback_requires_user_gesture(false);
        }
    }

    let mut session = Session::new(args.kind);
    let mut deadline: Option<Instant> = None;
    event_loop.run(move |event, _, control_flow| {
        let mut actions = Vec::new();
        match event {
            Event::UserEvent(UserEvent::Host(m)) => actions = session.on_host(m),
            Event::UserEvent(UserEvent::HostGone) => actions = session.on_host_gone(),
            Event::UserEvent(UserEvent::Page(m)) => actions = session.on_page(m),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                actions = session.on_window_close();
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. })
                if deadline.is_some_and(|d| Instant::now() >= d) =>
            {
                deadline = None;
                actions = session.on_deadline();
            }
            _ => {}
        }
        for a in actions {
            match a {
                Action::ToPage(v) => {
                    let _ =
                        webview.evaluate_script(&format!("window.__pa&&window.__pa.onHost({})", v));
                }
                Action::ToHost(m) => send_host(&writer, &m),
                Action::Show { title } => {
                    window.set_title(&title);
                    window.set_visible(true);
                    window.set_focus();
                }
                Action::Hide => window.set_visible(false),
                Action::SetFullscreen(on) => {
                    window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
                }
                Action::ArmDeadline(d) => deadline = Some(Instant::now() + d),
                Action::Exit => {
                    *control_flow = ControlFlow::Exit;
                    return;
                }
            }
        }
        *control_flow = match deadline {
            Some(d) => ControlFlow::WaitUntil(d),
            None => ControlFlow::Wait,
        };
    })
}
