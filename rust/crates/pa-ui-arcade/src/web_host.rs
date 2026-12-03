//! The browser build's cabinet: the Phaser client's `#pa-arc` overlay (header, stage, bar) as real
//! DOM over the canvas, with the emulator page in an `<iframe srcdoc>` on the stage. A srcdoc
//! frame shares the page's origin, so the emulator fetches `/arcade/content/…` with the session
//! cookie exactly as the TypeScript did, and `/jsdos/` + `/emulatorjs/` from the same origin.
//!
//! Each session has its own frame. Closing hides the frame instead of removing it, because the
//! save is taken by the emulator inside it (persist needs the worker alive); it is removed once
//! the page reports `stopped`, or after a deadline.

use std::cell::RefCell;

use serde_json::Value;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Document, Element, HtmlElement, HtmlIFrameElement};

const HOST_PAGE: &str = include_str!("../assets/host.html");

const CSS: &str = "
#pa-arc{position:fixed;left:50%;top:50%;transform:translate(-50%,-50%);z-index:130;display:none;
  width:min(94vw,64rem);height:min(90vh,44rem);flex-direction:column;background:#1c1a19;border:2px solid #0a0908;
  border-radius:0.6rem;color:#f1efec;font-family:'FS Pixel Sans',ui-monospace,monospace;overflow:hidden;
  box-shadow:inset 0 2px 0 #292725,inset 0 -3px 0 #030303,0 12px 28px rgba(0,0,0,.55);}
#pa-arc:fullscreen{width:100%;height:100%;left:0;top:0;transform:none;border:0;border-radius:0;max-width:none;}
#pa-arc .pa-arc-head{display:flex;align-items:center;gap:0.6rem;padding:0.6rem 0.85rem;background:#1c1a19;
  border-bottom:2px solid #0a0908;box-shadow:inset 0 -1px 0 #2c2a28;}
#pa-arc .pa-arc-head .title{font-size:1.2rem;color:#f5f3f0;font-weight:600;letter-spacing:.3px;}
#pa-arc .pa-arc-head .sub{color:#818586;font-size:0.85rem;}
#pa-arc .pa-arc-head .status{margin-left:auto;font-size:0.85rem;color:#7fbf6a;}
#pa-arc .pa-arc-head .status.err{color:#f2a1a1;}
#pa-arc .pa-arc-stage{flex:1;min-height:0;position:relative;background:#000;}
#pa-arc .pa-arc-dos{position:absolute;inset:0;}
#pa-arc .pa-arc-dos iframe{position:absolute;inset:0;width:100%;height:100%;border:0;background:#000;}
#pa-arc .pa-arc-msg{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;
  color:#adb0b2;font-size:1rem;text-align:center;padding:1rem;white-space:pre-line;}
#pa-arc .pa-arc-bar{display:flex;align-items:center;justify-content:center;gap:0.5rem;flex-wrap:wrap;
  padding:0.55rem;background:#1c1a19;border-top:2px solid #0a0908;box-shadow:inset 0 1px 0 #2c2a28;}
#pa-arc .pa-arc-bar .hint{color:#818586;font-size:0.82rem;margin-right:auto;padding-left:0.35rem;}
#pa-arc .pa-arc-bar button{cursor:pointer;background:#242220;border:2px solid #0a0908;color:#f1efec;
  border-radius:0.45rem;font:0.95rem 'FS Pixel Sans',monospace;padding:0.5rem 0.7rem;
  box-shadow:inset 0 2px 0 #4a4744,inset 0 -3px 0 #050505;}
#pa-arc .pa-arc-bar button:hover{background:#2e2b28;}
#pa-arc .pa-arc-bar button.leave{background:#7c2634;border-color:#0a0908;color:#f1d0d6;
  box-shadow:inset 0 2px 0 #b34a5a,inset 0 -3px 0 #45111a;}
";

#[derive(Default)]
struct State {
    frames: Vec<(u32, HtmlIFrameElement)>,
    events: Vec<(u32, Value)>,
    leave: bool,
    listening: bool,
}

thread_local! { static ST: RefCell<State> = RefCell::new(State::default()); }

fn doc() -> Option<Document> {
    web_sys::window()?.document()
}

fn root(doc: &Document) -> Option<Element> {
    if let Some(r) = doc.get_element_by_id("pa-arc") {
        return Some(r);
    }
    let style = doc.create_element("style").ok()?;
    style.set_id("pa-arc-style");
    style.set_text_content(Some(CSS));
    doc.head()?.append_child(&style).ok()?;
    let r = doc.create_element("div").ok()?;
    r.set_id("pa-arc");
    r.set_inner_html(
        "<div class=\"pa-arc-head\"><span class=\"title\"></span><span class=\"sub\"></span><span class=\"status\"></span></div>\
         <div class=\"pa-arc-stage\"><div class=\"pa-arc-dos\"></div><div class=\"pa-arc-msg\"></div></div>\
         <div class=\"pa-arc-bar\"><span class=\"hint\">Mouse look \u{b7} Esc releases the mouse</span>\
         <button data-full title=\"Fullscreen\">\u{26f6} Fullscreen</button><button data-leave class=\"leave\">Leave</button></div>",
    );
    doc.body()?.append_child(&r).ok()?;
    let full = Closure::<dyn FnMut()>::new(toggle_fullscreen);
    if let Some(b) = r
        .query_selector("[data-full]")
        .ok()
        .flatten()
        .and_then(|e| e.dyn_into::<HtmlElement>().ok())
    {
        b.set_onclick(Some(full.as_ref().unchecked_ref()));
    }
    full.forget();
    let leave = Closure::<dyn FnMut()>::new(|| ST.with(|s| s.borrow_mut().leave = true));
    if let Some(b) = r
        .query_selector("[data-leave]")
        .ok()
        .flatten()
        .and_then(|e| e.dyn_into::<HtmlElement>().ok())
    {
        b.set_onclick(Some(leave.as_ref().unchecked_ref()));
    }
    leave.forget();
    Some(r)
}

fn listen() {
    if ST.with(|s| std::mem::replace(&mut s.borrow_mut().listening, true)) {
        return;
    }
    let cb = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|e: web_sys::MessageEvent| {
        let Some(src) = e.source() else { return };
        let Some(text) = js_sys::JSON::stringify(&e.data()).ok().and_then(|s| s.as_string()) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if v.get("pa").and_then(Value::as_str) != Some("arcade") {
            return;
        }
        ST.with(|s| {
            let mut s = s.borrow_mut();
            let id = s
                .frames
                .iter()
                .find(|(_, f)| f.content_window().is_some_and(|w| js_sys::Object::is(&w, &src)))
                .map(|(id, _)| *id);
            if let Some(id) = id {
                s.events.push((id, v["m"].clone()));
            }
        });
    });
    if let Some(w) = web_sys::window() {
        let _ = w.add_event_listener_with_callback("message", cb.as_ref().unchecked_ref());
    }
    cb.forget();
}

fn set_text(sel: &str, text: &str) {
    if let Some(e) = doc().and_then(|d| d.query_selector(&format!("#pa-arc {sel}")).ok().flatten()) {
        e.set_text_content(Some(text));
    }
}

fn styled(sel: &str) -> Option<HtmlElement> {
    doc()?
        .query_selector(&format!("#pa-arc {sel}"))
        .ok()
        .flatten()?
        .dyn_into::<HtmlElement>()
        .ok()
}

/// Show the overlay for a new session and give it a fresh frame; the page asks for its config
/// with a `ready` event.
pub fn open(id: u32, title: &str, blurb: &str) {
    let Some(d) = doc() else { return };
    let Some(r) = root(&d) else { return };
    listen();
    ST.with(|s| s.borrow_mut().leave = false);
    set_text(".pa-arc-head .title", &format!("\u{1f579} {title}"));
    set_text(".pa-arc-head .sub", &format!("\u{b7} {blurb}"));
    set_status("\u{2026} loading", false);
    set_message(Some("Loading emulator\u{2026}"));
    if let Some(h) = r.dyn_ref::<HtmlElement>() {
        let _ = h.style().set_property("display", "flex");
    }
    let Some(stage) = d.query_selector("#pa-arc .pa-arc-dos").ok().flatten() else {
        return;
    };
    let Ok(frame) = d.create_element("iframe") else { return };
    let Ok(frame) = frame.dyn_into::<HtmlIFrameElement>() else {
        return;
    };
    let page = HOST_PAGE.replacen("<head>", "<head><script>window.PA_MODE='iframe';</script>", 1);
    frame.set_srcdoc(&page);
    let _ = frame.set_attribute("allow", "fullscreen; autoplay; gamepad");
    let _ = frame.set_attribute("allowfullscreen", "");
    let _ = frame.set_attribute("title", title);
    if stage.append_child(&frame).is_ok() {
        ST.with(|s| s.borrow_mut().frames.push((id, frame)));
    }
}

pub fn set_status(text: &str, err: bool) {
    set_text(".pa-arc-head .status", text);
    if let Some(e) = styled(".pa-arc-head .status") {
        let _ = e.class_list().toggle_with_force("err", err);
    }
}

pub fn set_message(text: Option<&str>) {
    set_text(".pa-arc-msg", text.unwrap_or(""));
    if let Some(e) = styled(".pa-arc-msg") {
        let _ = e
            .style()
            .set_property("display", if text.is_some() { "flex" } else { "none" });
    }
}

/// Send a command (`{t:'boot',config}`, `{t:'close'}`, `{t:'focus'}`) to a session's page.
pub fn post(id: u32, cmd: &Value) {
    let msg = serde_json::json!({ "pa": "arcade", "m": cmd }).to_string();
    let Ok(js) = js_sys::JSON::parse(&msg) else { return };
    ST.with(|s| {
        if let Some((_, f)) = s.borrow().frames.iter().find(|(i, _)| *i == id)
            && let Some(w) = f.content_window()
        {
            let _ = w.post_message(&js, "*");
        }
    });
}

/// Give the frame the keyboard (the game, not the world, gets the keys).
pub fn focus(id: u32) {
    ST.with(|s| {
        if let Some((_, f)) = s.borrow().frames.iter().find(|(i, _)| *i == id) {
            let _ = f.focus();
        }
    });
}

/// Hide the overlay (the closing session's frame stays alive, hidden, until it has saved).
pub fn hide(id: u32) {
    if let Some(d) = doc() {
        if let (Some(fs), Some(r)) = (d.fullscreen_element(), d.get_element_by_id("pa-arc"))
            && fs == r
        {
            d.exit_fullscreen();
        }
        if let Some(r) = d
            .get_element_by_id("pa-arc")
            .and_then(|r| r.dyn_into::<HtmlElement>().ok())
        {
            let _ = r.style().set_property("display", "none");
        }
    }
    ST.with(|s| {
        if let Some((_, f)) = s.borrow().frames.iter().find(|(i, _)| *i == id) {
            let _ = f.style().set_property("display", "none");
        }
    });
}

/// Remove a session's frame for good.
pub fn destroy(id: u32) {
    ST.with(|s| {
        s.borrow_mut().frames.retain(|(i, f)| {
            if *i == id {
                f.remove();
                false
            } else {
                true
            }
        });
    });
}

/// Events from the pages since last asked, as `(session, event)`.
pub fn take_events() -> Vec<(u32, Value)> {
    ST.with(|s| std::mem::take(&mut s.borrow_mut().events))
}

/// Whether Leave was pressed since last asked.
pub fn take_leave() -> bool {
    ST.with(|s| std::mem::replace(&mut s.borrow_mut().leave, false))
}

fn toggle_fullscreen() {
    let Some(d) = doc() else { return };
    if d.fullscreen_element().is_some() {
        d.exit_fullscreen();
    } else if let Some(r) = d.get_element_by_id("pa-arc") {
        let _ = r.request_fullscreen();
    }
}
