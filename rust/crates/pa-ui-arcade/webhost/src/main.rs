//! `pixel-arcade-host --url <http://127.0.0.1:…/s/<token>/> [--title <t>]`
//!
//! Shows one arcade session's emulator page (served by the client's loopback bridge) in a native
//! window. The protocol with the client is line-based and deliberately tiny:
//!
//! * stdin  `quit` | `fullscreen` | `focus` — and EOF (the client went away) means quit;
//! * stdout `close-requested` when the user closes the window. The window stays open: the client
//!   answers by asking the page to persist the save, and then sends `quit`.
//!
//! The page itself never leaves the loopback origin it was opened on: navigation elsewhere and new
//! windows are refused, and nothing outlives the process (incognito, no devtools).

// A GUI program on Windows: a console-subsystem child of the (GUI) client would open a console
// window beside the cabinet. The stdin/stdout pipes the client hands over work either way.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::io::{BufRead, Write};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Fullscreen, WindowBuilder};
use wry::{NewWindowResponse, WebViewBuilder};

enum Cmd {
    Quit,
    Fullscreen,
    Focus,
}

fn arg(name: &str) -> Option<String> {
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == name {
            return it.next();
        }
    }
    None
}

fn main() -> std::process::ExitCode {
    let Some(url) = arg("--url") else {
        eprintln!("usage: pixel-arcade-host --url <loopback url> [--title <title>]");
        return std::process::ExitCode::from(2);
    };
    // Only the client's own bridge, never anything else.
    let origin = match url.strip_prefix("http://127.0.0.1:").and_then(|r| r.split_once('/')) {
        Some((port, _)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            format!("http://127.0.0.1:{port}/")
        }
        _ => {
            eprintln!("pixel-arcade-host: refusing a non-loopback url");
            return std::process::ExitCode::from(2);
        }
    };
    let title = arg("--title").unwrap_or_else(|| "Arcade".into());

    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("pixel-arcade-host: no display");
        return std::process::ExitCode::from(3);
    }

    let event_loop = EventLoopBuilder::<Cmd>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let cmd = match line.as_deref().map(str::trim) {
                Ok("quit") | Err(_) => Cmd::Quit,
                Ok("fullscreen") => Cmd::Fullscreen,
                Ok("focus") => Cmd::Focus,
                Ok(_) => continue,
            };
            let quit = matches!(cmd, Cmd::Quit);
            if proxy.send_event(cmd).is_err() || quit {
                return;
            }
        }
        let _ = proxy.send_event(Cmd::Quit);
    });

    let window = match WindowBuilder::new()
        .with_title(&title)
        .with_inner_size(LogicalSize::new(1024.0, 704.0))
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            eprintln!("pixel-arcade-host: cannot create the window: {e}");
            return std::process::ExitCode::from(3);
        }
    };

    let nav_origin = origin.clone();
    let builder = WebViewBuilder::new()
        .with_url(&url)
        .with_navigation_handler(move |u| u.starts_with(&nav_origin) || u == "about:blank")
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_devtools(false)
        .with_incognito(true)
        .with_autoplay(true)
        .with_clipboard(false);

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        match window.default_vbox() {
            Some(vbox) => builder.build_gtk(vbox),
            None => Err(wry::Error::MessageSender),
        }
    };
    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(&window);

    let webview = match webview {
        Ok(w) => w,
        Err(e) => {
            eprintln!("pixel-arcade-host: cannot create the web view: {e}");
            return std::process::ExitCode::from(3);
        }
    };

    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::glib::prelude::ObjectExt as _;
        use webkit2gtk::{PermissionRequestExt as _, SettingsExt as _, WebViewExt as _};
        use wry::WebViewExtUnix;
        let view = webview.webview();
        if let Some(settings) = view.settings() {
            settings.set_enable_webrtc(true);
            settings.set_media_playback_requires_user_gesture(false);
        }
        // Doom's mouse look needs the pointer lock (js-dos `mouseCapture`). WebKitGTK asks for it
        // as a permission, and an unanswered one is left to its default; the page is the client's
        // own loopback one, so it is granted. The bindings have no type for this request, hence
        // the GType name; every other request keeps WebKit's default.
        view.connect_permission_request(|_, req| {
            if req.type_().name() == "WebKitPointerLockPermissionRequest" {
                req.allow();
                return true;
            }
            false
        });
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "close-requested");
                let _ = out.flush();
            }
            Event::UserEvent(Cmd::Quit) => *control_flow = ControlFlow::Exit,
            Event::UserEvent(Cmd::Fullscreen) => {
                let on = window.fullscreen().is_none();
                window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
            }
            Event::UserEvent(Cmd::Focus) => {
                window.set_visible(true);
                window.set_focus();
                let _ = webview.focus();
            }
            _ => {}
        }
    });
}
