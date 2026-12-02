//! Typed route clients. Each function returns the server's refusal reason verbatim.
//!
//! HTTP-24, HTTP-25, HTTP-27, HTTP-28, HTTP-29, EDITORS-54, EDITORS-55, EDITORS-65, EDITORS-66,
//! SCENE-71. A non-2xx answer is [`NetError::Status`] whose `reason` is the text to show, a thrown
//! request is [`NetError::Transport`] (use [`NetError::message_or`] for the caller's fallback).

use serde_json::{Map, Value, json};

use crate::NetError;
use crate::http::{Http, HttpResponse};
use crate::util::encode_uri_component;

/// `POST /art/avatar` and `POST /art/asset/:type/:name` (PNG body, `X-Pixel-Sheet` header).
pub mod art {
    use super::*;

    /// The server's byte cap for one sheet (`MAX_SHEET_PNG_BYTES`).
    pub const MAX_SHEET_PNG_BYTES: usize = 2 * 1024 * 1024;
    /// The server's cap on the metadata header, in bytes.
    pub const MAX_META_BYTES: usize = 4096;
    /// `MAX_CHAR_DIM`.
    pub const MAX_CHAR_DIM: u32 = 64;
    /// `MAX_SHEET_CELLS` = 4 * 24 * 64 * 64.
    pub const MAX_SHEET_CELLS: u64 = 4 * 24 * 64 * 64;
    /// `MAX_TRACK_FRAMES`.
    pub const MAX_TRACK_FRAMES: u32 = 64;
    /// Direction rows a sheet may have.
    pub const MAX_ROWS: u32 = 4;

    /// The `x-pixel-sheet` header text: `JSON.stringify({name, spec?, petConfig?})`. `spec_json`
    /// and `pet_config_json` are already-serialised JSON (their key order is the caller's), and
    /// are left out when `None` (the original leaves out a falsy one).
    pub fn sheet_header(
        name: &str,
        spec_json: Option<&str>,
        pet_config_json: Option<&str>,
    ) -> String {
        let mut out = format!(
            "{{\"name\":{}",
            serde_json::to_string(name).unwrap_or_else(|_| "\"\"".into())
        );
        if let Some(s) = spec_json {
            out.push_str(",\"spec\":");
            out.push_str(s);
        }
        if let Some(p) = pet_config_json {
            out.push_str(",\"petConfig\":");
            out.push_str(p);
        }
        out.push('}');
        out
    }

    /// The server's gate on a sheet (`sheetFromPng`), in the server's order and with its words,
    /// without decoding anything, so an editor can refuse what the server would refuse
    /// (EDITORS-55) before it uploads up to 2 MiB. `frame` is the size the sheet claims.
    pub fn precheck_sheet(png: &[u8], frame: (u32, u32)) -> Result<(), String> {
        if png.len() > MAX_SHEET_PNG_BYTES {
            return Err(format!("over {MAX_SHEET_PNG_BYTES} bytes"));
        }
        let head = png_header(png).ok_or_else(|| "not a PNG".to_owned())?;
        check_depth_interlace(&head)?;
        let (w, h) = (head.width, head.height);
        if w < 1 || h < 1 {
            return Err("empty".to_owned());
        }
        if u64::from(w) * u64::from(h) > MAX_SHEET_CELLS {
            return Err(format!("{w}×{h} is over {MAX_SHEET_CELLS} pixels"));
        }
        let (fw, fh) = frame;
        if !(1..=MAX_CHAR_DIM).contains(&fw) || !(1..=MAX_CHAR_DIM).contains(&fh) {
            return Err(format!("frame {fw}×{fh}"));
        }
        if w % fw != 0 || h % fh != 0 {
            return Err(format!("{w}×{h} is not a whole number of {fw}×{fh} cells"));
        }
        let frames = w / fw;
        let rows = h / fh;
        if frames > MAX_TRACK_FRAMES {
            return Err(format!("{frames} frames per row"));
        }
        if rows > MAX_ROWS {
            return Err(format!("{rows} direction rows"));
        }
        Ok(())
    }

    /// The server's check of the metadata header before anything else: present, within the byte
    /// cap, valid JSON, an object.
    pub fn precheck_header(header: &str) -> Result<(), String> {
        if header.is_empty() {
            return Err("missing sheet metadata".to_owned());
        }
        if header.len() > MAX_META_BYTES {
            return Err("sheet metadata too long".to_owned());
        }
        match serde_json::from_str::<Value>(header) {
            Err(_) => Err("sheet metadata is not JSON".to_owned()),
            Ok(Value::Object(_)) => Ok(()),
            Ok(_) => Err("sheet metadata is not an object".to_owned()),
        }
    }

    async fn post(
        http: &Http,
        path: &str,
        png: Vec<u8>,
        sheet_header: &str,
    ) -> Result<(), NetError> {
        let res = http
            .post(
                path,
                &[
                    ("content-type", "application/octet-stream"),
                    ("x-pixel-sheet", sheet_header),
                ],
                png,
            )
            .await?;
        ok_or_refusal(&res)
    }

    /// Saves the own avatar.
    pub async fn save_avatar(
        http: &Http,
        png: Vec<u8>,
        sheet_header: &str,
    ) -> Result<(), NetError> {
        post(http, "/art/avatar", png, sheet_header).await
    }

    /// Saves a gallery skin or pet (admin).
    pub async fn save_asset(
        http: &Http,
        asset_type: &str,
        name: &str,
        png: Vec<u8>,
        sheet_header: &str,
    ) -> Result<(), NetError> {
        let path = format!(
            "/art/asset/{}/{}",
            encode_uri_component(asset_type),
            encode_uri_component(name)
        );
        post(http, &path, png, sheet_header).await
    }
}

/// The bytes a PNG's IHDR declares, without decoding.
pub(crate) struct PngHead {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub interlace: u8,
}

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// `readPngHeader`: at least 33 bytes, the signature, `IHDR` first.
pub(crate) fn png_header(b: &[u8]) -> Option<PngHead> {
    if b.len() < 33 || b[..8] != PNG_SIGNATURE || &b[12..16] != b"IHDR" {
        return None;
    }
    let be = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    Some(PngHead {
        width: be(16),
        height: be(20),
        bit_depth: b[24],
        interlace: b[28],
    })
}

fn check_depth_interlace(head: &PngHead) -> Result<(), String> {
    if head.bit_depth != 8 {
        return Err(format!("bit depth {}", head.bit_depth));
    }
    if head.interlace != 0 {
        return Err("interlaced".to_owned());
    }
    Ok(())
}

/// 2xx is `Ok`; anything else is the refusal with the server's reason verbatim.
fn ok_or_refusal(res: &HttpResponse) -> Result<(), NetError> {
    if res.is_ok() {
        Ok(())
    } else {
        Err(res.refusal())
    }
}

/// `POST /tv/screen` with the ticket; clear.
pub mod tv {
    use super::*;

    /// The server's byte cap for a picture (`MAX_TV_PNG_BYTES`).
    pub const MAX_TV_PNG_BYTES: usize = 3 * 1024 * 1024;
    /// `TV_MAX_FRAME_W`.
    pub const MAX_FRAME_W: u32 = 128;
    /// `TV_MAX_FRAME_H`.
    pub const MAX_FRAME_H: u32 = 96;
    /// `TV_MAX_FRAMES`.
    pub const MAX_FRAMES: u32 = 48;
    /// `TV_SHEET_MAX_W`.
    pub const SHEET_MAX_W: u32 = 2048;
    /// The server's cap on the metadata header.
    pub const MAX_META_BYTES: usize = 2048;

    /// `tvGrid`: the packed sheet's size for `frames` frames of `frame_w` by `frame_h`.
    pub fn grid(frame_w: u32, frame_h: u32, frames: u32) -> (u32, u32) {
        let cols = (SHEET_MAX_W / frame_w.max(1)).min(frames).max(1);
        let rows = frames.div_ceil(cols).max(1);
        (cols * frame_w, rows * frame_h)
    }

    /// The `x-pixel-tv` header of an upload: `{"ticket":..,"frameW":..,"frameH":..,"delays":[..]}`.
    pub fn upload_header(ticket: &str, frame_w: u32, frame_h: u32, delays: &[u32]) -> String {
        let delays: Vec<String> = delays.iter().map(u32::to_string).collect();
        format!(
            "{{\"ticket\":{},\"frameW\":{frame_w},\"frameH\":{frame_h},\"delays\":[{}]}}",
            serde_json::to_string(ticket).unwrap_or_else(|_| "\"\"".into()),
            delays.join(",")
        )
    }

    /// The `x-pixel-tv` header of a clear: `{"ticket":..}`.
    pub fn clear_header(ticket: &str) -> String {
        format!(
            "{{\"ticket\":{}}}",
            serde_json::to_string(ticket).unwrap_or_else(|_| "\"\"".into())
        )
    }

    /// The server's gate on a picture (`screenFromPng`) in its order and words, so a picture the
    /// server would refuse is never sent. `frames` is the number of delays.
    pub fn precheck_upload(
        png: &[u8],
        frame_w: u32,
        frame_h: u32,
        frames: u32,
    ) -> Result<(), String> {
        if png.len() > MAX_TV_PNG_BYTES {
            return Err(format!("over {MAX_TV_PNG_BYTES} bytes"));
        }
        let head = png_header(png).ok_or_else(|| "not a PNG".to_owned())?;
        check_depth_interlace(&head)?;
        let (w, h) = (head.width, head.height);
        if w < 1 || h < 1 {
            return Err("empty".to_owned());
        }
        let largest = grid(MAX_FRAME_W, MAX_FRAME_H, MAX_FRAMES);
        if u64::from(w) * u64::from(h) > u64::from(largest.0) * u64::from(largest.1) {
            return Err(format!("{w}×{h} is too many pixels"));
        }
        if frame_w < 1 || frame_h < 1 || frame_w > MAX_FRAME_W || frame_h > MAX_FRAME_H {
            return Err(format!("frame {frame_w}×{frame_h}"));
        }
        if !(1..=MAX_FRAMES).contains(&frames) {
            return Err(format!("{frames} frames"));
        }
        let want = grid(frame_w, frame_h, frames);
        if (w, h) != want {
            return Err(format!(
                "{w}×{h} is not {frames} frames of {frame_w}×{frame_h}"
            ));
        }
        Ok(())
    }

    /// Uploads a packed picture (`X-Pixel-Tv` header). The ticket is spent only on success.
    pub async fn upload(
        http: &Http,
        ticket: &str,
        png: Vec<u8>,
        tv_header: &str,
    ) -> Result<(), NetError> {
        let _ = ticket; // the ticket travels inside the header, which the caller built with it
        let res = http
            .post(
                "/tv/screen",
                &[("content-type", "image/png"), ("x-pixel-tv", tv_header)],
                png,
            )
            .await?;
        ok_or_refusal(&res)
    }

    /// HTTP-26: fetches the picture a synced `tvScreens` entry names (`src` is a path such as
    /// `/tv/uponu/0,16/<24 hex>`), once per picture however often the scene reconciles. Only the
    /// CURRENT hash is served (404 otherwise); the answer is immutable by its hash.
    pub async fn fetch_picture(http: &Http, src: &str) -> Result<Vec<u8>, NetError> {
        let res = http.get(src, None).await?;
        match res.status {
            200..=299 => Ok(res.body),
            401 => Err(NetError::Unauthorized),
            s => Err(NetError::Status {
                status: s,
                reason: res.error_text().unwrap_or_else(|| format!("HTTP {s}")),
            }),
        }
    }

    /// Switches the television off. `POST /tv/screen/clear` with `x-pixel-tv: {"ticket":..}` and
    /// no body.
    pub async fn clear(http: &Http, ticket: &str) -> Result<(), NetError> {
        let header = clear_header(ticket);
        let rb = http
            .request(reqwest::Method::POST, "/tv/screen/clear")?
            .header("x-pixel-tv", header);
        let res = http.send(rb).await?;
        ok_or_refusal(&res)
    }
}

/// Account settings over HTTP (TOTP enrol/remove, SSO link).
pub mod account {
    use super::*;
    use crate::auth::{PairingStart, PollEnd, PollStep, interpret_pairing_start, poll_until};
    use std::sync::atomic::AtomicBool;

    /// What the settings dialogs show when the request itself failed.
    pub const UNREACHABLE: &str = "Could not reach the server — try again.";
    /// Fallback of the two-factor dialogs.
    pub const DIDNT_WORK: &str = "That did not work — try again.";
    /// SSO link: could not start.
    pub const LINK_START_ERROR: &str = "Could not start the connection — try again.";
    /// SSO link: the poll was refused without a reason.
    pub const LINK_INCOMPLETE: &str = "The connection did not complete.";
    /// SSO link: disconnect failed without a reason.
    pub const DISCONNECT_FAILED: &str = "Could not disconnect.";

    fn lenient(res: &HttpResponse) -> Map<String, Value> {
        match res.json() {
            Some(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }

    /// GET a JSON route (bearer, JSON answer). A non-2xx is a [`NetError::Status`] with the
    /// server's `error` text (empty when there is none).
    pub async fn get_json(http: &Http, path: &str) -> Result<Value, NetError> {
        let res = http.get(path, None).await?;
        if res.is_ok() {
            res.json().ok_or_else(|| NetError::Status {
                status: res.status,
                reason: String::new(),
            })
        } else {
            Err(NetError::Status {
                status: res.status,
                reason: res.error_text().unwrap_or_default(),
            })
        }
    }

    /// POST JSON; same interpretation as [`get_json`].
    pub async fn post_json(http: &Http, path: &str, body: &Value) -> Result<Value, NetError> {
        let res = http.post_json(path, body).await?;
        if res.is_ok() {
            Ok(res.json().unwrap_or_else(|| json!({})))
        } else {
            Err(NetError::Status {
                status: res.status,
                reason: res.error_text().unwrap_or_default(),
            })
        }
    }

    /// `post()` of `totpSettings.ts`: `ok`, the answer leniently parsed (`{}` on failure), and a
    /// thrown request answering `{error: UNREACHABLE}`.
    #[derive(Debug, Clone, PartialEq)]
    pub struct Reply {
        /// 2xx.
        pub ok: bool,
        /// The JSON object the server answered, or `{}`.
        pub data: Map<String, Value>,
    }

    impl Reply {
        /// `errorOf`: `data.error` when it is a string, else `fallback`.
        pub fn error_or(&self, fallback: &str) -> String {
            match self.data.get("error") {
                Some(Value::String(s)) => s.clone(),
                _ => fallback.to_owned(),
            }
        }
    }

    /// POST a JSON body the way the settings dialogs do.
    pub async fn post(http: &Http, path: &str, body: &Value) -> Reply {
        match http.post_json(path, body).await {
            Ok(res) => Reply {
                ok: res.is_ok(),
                data: lenient(&res),
            },
            Err(_) => {
                let mut data = Map::new();
                data.insert("error".to_owned(), Value::String(UNREACHABLE.to_owned()));
                Reply { ok: false, data }
            }
        }
    }

    /// `GET /account/totp`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TotpStatus {
        /// Two-factor sign-in is on.
        pub enabled: bool,
        /// An enrolment is half done.
        pub pending: bool,
        /// Recovery codes still unused.
        pub recovery_codes_left: u32,
        /// The account has a password (two-factor guards signing in with it).
        pub has_password: bool,
    }

    /// The status, or `None` when the call failed (the whole block is hidden then).
    pub async fn totp_status(http: &Http) -> Option<TotpStatus> {
        let v = get_json(http, "/account/totp").await.ok()?;
        let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        Some(TotpStatus {
            enabled: b("enabled"),
            pending: b("pending"),
            recovery_codes_left: v
                .get("recoveryCodesLeft")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            has_password: b("hasPassword"),
        })
    }

    /// `POST /account/totp/setup`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TotpSetup {
        /// The base32 secret (never logged).
        pub secret: String,
        /// `otpauth://totp/...` (never logged: it contains the secret).
        pub uri: String,
        /// The server's QR as SVG text (an equivalent can be drawn from `uri`).
        pub qr_svg: String,
    }

    /// Starts the enrolment. `Err(message)` is what the alert shows (`Could not start the setup.`
    /// when the server gave no text); the answer must carry a string `secret` and `qrSvg`.
    pub async fn totp_setup(http: &Http) -> Result<TotpSetup, String> {
        let r = post(http, "/account/totp/setup", &json!({})).await;
        let s = |k: &str| r.data.get(k).and_then(Value::as_str).map(str::to_owned);
        match (r.ok, s("secret"), s("qrSvg")) {
            (true, Some(secret), Some(qr_svg)) => Ok(TotpSetup {
                secret,
                uri: s("uri").unwrap_or_default(),
                qr_svg,
            }),
            _ => Err(r.error_or("Could not start the setup.")),
        }
    }

    fn codes_of(r: &Reply) -> Vec<String> {
        match r.data.get("recoveryCodes") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        }
    }

    async fn with_codes(
        http: &Http,
        path: &str,
        code: &str,
        password: &str,
    ) -> Result<Vec<String>, String> {
        let r = post(http, path, &json!({ "code": code, "password": password })).await;
        if r.ok {
            Ok(codes_of(&r))
        } else {
            Err(r.error_or(DIDNT_WORK))
        }
    }

    /// `POST /account/totp/enable`: the recovery codes, shown ONCE, or the message to show.
    pub async fn totp_enable(
        http: &Http,
        code: &str,
        password: &str,
    ) -> Result<Vec<String>, String> {
        with_codes(http, "/account/totp/enable", code, password).await
    }

    /// `POST /account/totp/cancel`: sent when the setup dialog is dismissed.
    pub async fn totp_cancel(http: &Http) {
        let _ = post(http, "/account/totp/cancel", &json!({})).await;
    }

    /// `POST /account/totp/disable`.
    pub async fn totp_disable(http: &Http, code: &str, password: &str) -> Result<(), String> {
        with_codes(http, "/account/totp/disable", code, password)
            .await
            .map(|_| ())
    }

    /// `POST /account/totp/recovery`: replaces the recovery codes.
    pub async fn totp_recovery(
        http: &Http,
        code: &str,
        password: &str,
    ) -> Result<Vec<String>, String> {
        with_codes(http, "/account/totp/recovery", code, password).await
    }

    /// `GET /auth/oauth/link/status`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SsoStatus {
        /// A provider is configured (the Settings block shows only then).
        pub enabled: bool,
        /// The provider's label.
        pub label: String,
        /// This account is connected.
        pub linked: bool,
        /// ISO time or similar, when known.
        pub connected_at: Option<String>,
        /// Disconnecting is allowed.
        pub can_disconnect: bool,
        /// Why it is not.
        pub disconnect_blocked_reason: Option<String>,
    }

    /// The link status, or `None` on any failure (the block is hidden).
    pub async fn sso_status(http: &Http) -> Option<SsoStatus> {
        let v = get_json(http, "/auth/oauth/link/status").await.ok()?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        Some(SsoStatus {
            enabled: b("enabled"),
            label: s("label").unwrap_or_default(),
            linked: b("linked"),
            connected_at: s("connectedAt"),
            can_disconnect: b("canDisconnect"),
            disconnect_blocked_reason: s("disconnectBlockedReason"),
        })
    }

    /// `POST /auth/oauth/link/start` (no body, no content type). A 409 says the account is
    /// already connected; the message is the server's.
    pub async fn sso_start(http: &Http) -> Result<PairingStart, String> {
        let rb = http
            .request(reqwest::Method::POST, "/auth/oauth/link/start")
            .map_err(|e| e.message_or(LINK_START_ERROR))?;
        match http.send(rb).await {
            Ok(res) => interpret_pairing_start(res.status, &res.body, LINK_START_ERROR)
                .map_err(|e| e.message_or(LINK_START_ERROR)),
            Err(_) => Err(LINK_START_ERROR.to_owned()),
        }
    }

    /// One poll of the link: `202` waits, any other 2xx is done (the body is not checked), a
    /// non-2xx is refused with `error ?? LINK_INCOMPLETE`, a thrown request is `Transport`.
    pub async fn sso_poll(http: &Http, device_code: &str) -> Result<PollStep<()>, NetError> {
        let res = http
            .post_json(
                "/auth/oauth/link/poll",
                &json!({ "deviceCode": device_code }),
            )
            .await?;
        if res.status == 202 {
            Ok(PollStep::Pending)
        } else if res.is_ok() {
            Ok(PollStep::Done(()))
        } else {
            Err(NetError::Status {
                status: res.status,
                reason: res
                    .error_text()
                    .unwrap_or_else(|| LINK_INCOMPLETE.to_owned()),
            })
        }
    }

    /// Runs the link loop after the browser was opened. Reaching the deadline is silent in the
    /// original (no message): the caller shows none for [`PollEnd::TimedOut`].
    pub async fn sso_run(http: &Http, start: &PairingStart, cancel: &AtomicBool) -> PollEnd<()> {
        poll_until(start.interval, start.expires_in, cancel, || {
            sso_poll(http, &start.device_code)
        })
        .await
    }

    /// `POST /auth/oauth/link/disconnect`: `Err(message)` is `error ?? 'Could not disconnect.'`,
    /// and a thrown request shows the same fallback (the original showed nothing at all).
    pub async fn sso_disconnect(http: &Http) -> Result<(), String> {
        let rb = http
            .request(reqwest::Method::POST, "/auth/oauth/link/disconnect")
            .map_err(|_| DISCONNECT_FAILED.to_owned())?;
        match http.send(rb).await {
            Ok(res) if res.is_ok() => Ok(()),
            Ok(res) => Err(res
                .error_text()
                .unwrap_or_else(|| DISCONNECT_FAILED.to_owned())),
            Err(_) => Err(DISCONNECT_FAILED.to_owned()),
        }
    }
}

/// `/admin/*` (uniform 401/403 handling).
pub mod admin {
    use super::*;

    /// `ApiResult<T>` of `admin/api.ts`: `{ok, status, data?, error?}`.
    #[derive(Debug, Clone, PartialEq)]
    pub struct ApiResult {
        /// 2xx.
        pub ok: bool,
        /// HTTP status; 0 when the request itself failed.
        pub status: u16,
        /// The JSON answer (`{}` when it was not JSON); absent when the request failed.
        pub data: Option<Value>,
        /// `data.error` on a non-2xx, or the failure's message at status 0.
        pub error: Option<String>,
    }

    /// One admin call, with the result shape of the original: bearer, JSON in and out,
    /// `Content-Type: application/json` only when there is a body.
    pub async fn call_raw(
        http: &Http,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> ApiResult {
        let go = async {
            let m = reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|_| NetError::Transport(format!("bad method {method}")))?;
            let mut rb = http.request(m, path)?;
            if let Some(b) = body {
                let bytes =
                    serde_json::to_vec(b).map_err(|e| NetError::Transport(e.to_string()))?;
                rb = rb.header("content-type", "application/json").body(bytes);
            }
            http.send(rb).await
        };
        match go.await {
            Ok(res) => {
                let data = res.json().unwrap_or_else(|| json!({}));
                let ok = res.is_ok();
                let error = if ok {
                    None
                } else {
                    data.get("error").and_then(Value::as_str).map(str::to_owned)
                };
                ApiResult {
                    ok,
                    status: res.status,
                    data: Some(data),
                    error,
                }
            }
            Err(e) => ApiResult {
                ok: false,
                status: 0,
                data: None,
                error: Some(e.message_or("")),
            },
        }
    }

    /// One admin call: the JSON answer, or [`NetError::Status`] with the server's `error` text
    /// (401 and 403 included: the caller classifies by `status`).
    pub async fn call(
        http: &Http,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, NetError> {
        let r = call_raw(http, method, path, body).await;
        if r.ok {
            Ok(r.data.unwrap_or_else(|| json!({})))
        } else if r.status == 0 {
            Err(NetError::Transport(r.error.unwrap_or_default()))
        } else {
            Err(NetError::Status {
                status: r.status,
                reason: r.error.unwrap_or_default(),
            })
        }
    }
}

/// `/arcade/*` (catalog, allow-list, content with the ZIP-magic check done by pa-arcade).
pub mod arcade {
    use super::*;

    /// Catalog JSON. Public: sent without a bearer.
    pub async fn catalog(http: &Http) -> Result<Value, NetError> {
        let rb = http.request_public(reqwest::Method::GET, "/arcade/catalog")?;
        let res = http.send(rb).await?;
        if res.is_ok() {
            res.json().ok_or_else(|| NetError::Status {
                status: res.status,
                reason: String::new(),
            })
        } else {
            Err(NetError::Status {
                status: res.status,
                reason: res.error_text().unwrap_or_default(),
            })
        }
    }

    /// `GET /arcade/allowed-games?zone=&cabinet=` (public). Never errors on the server's side;
    /// `Err` here is a failed request, and the caller shows every game then (fail open).
    pub async fn allowed_games(
        http: &Http,
        zone: &str,
        cabinet: &str,
    ) -> Result<Vec<String>, NetError> {
        let path = format!(
            "/arcade/allowed-games?zone={}&cabinet={}",
            encode_uri_component(zone),
            encode_uri_component(cabinet)
        );
        let rb = http.request_public(reqwest::Method::GET, &path)?;
        let res = http.send(rb).await?;
        let v = res.json().filter(|_| res.is_ok()).ok_or(NetError::Status {
            status: res.status,
            reason: String::new(),
        })?;
        match v.get("gameIds") {
            Some(Value::Array(a)) => Ok(a
                .iter()
                .filter_map(|g| g.as_str().map(str::to_owned))
                .collect()),
            _ => Err(NetError::Status {
                status: res.status,
                reason: String::new(),
            }),
        }
    }

    /// Content bytes: `GET /arcade/content/<file>` with the bearer. A 401 is
    /// [`NetError::Unauthorized`] ("sign in required"), any other failure a `Status` ("not
    /// installed"). The `PK` magic of a js-dos bundle is checked by pa-arcade.
    pub async fn content(http: &Http, path: &str) -> Result<Vec<u8>, NetError> {
        let res = http.get(path, None).await?;
        match res.status {
            200..=299 => Ok(res.body),
            401 => Err(NetError::Unauthorized),
            s => Err(NetError::Status {
                status: s,
                reason: res.error_text().unwrap_or_default(),
            }),
        }
    }
}

/// A Mumble server the account's server suggests (`GET /mumble/config`, HTTP-29).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MumbleSuggestion {
    /// Host (a non-empty string).
    pub host: String,
    /// Port: the answer's when it is an integer, else 64738.
    pub port: u16,
    /// Channel, when non-empty.
    pub channel: Option<String>,
}

/// The client's reading of `/mumble/config`: ignored unless `host` is a non-empty string.
pub fn mumble_suggestion(v: &Value) -> Option<MumbleSuggestion> {
    let host = v
        .get("host")?
        .as_str()
        .filter(|h| !h.is_empty())?
        .to_owned();
    let port = v
        .get("port")
        .and_then(|p| {
            p.as_i64()
                .or_else(|| p.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64))
        })
        .and_then(|p| u16::try_from(p).ok())
        .unwrap_or(64738);
    let channel = v
        .get("channel")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .map(str::to_owned);
    Some(MumbleSuggestion {
        host,
        port,
        channel,
    })
}

/// The client's reading of `/timetracking/config`: used only when `baseUrl` is a non-empty string.
pub fn timetracking_base_url(v: &Value) -> Option<String> {
    v.get("baseUrl")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

async fn config_get(http: &Http, path: &str) -> Result<Value, NetError> {
    let res = http.get(path, None).await?;
    if res.is_ok() {
        res.json().ok_or_else(|| NetError::Status {
            status: res.status,
            reason: String::new(),
        })
    } else if res.status == 401 {
        Err(NetError::Unauthorized)
    } else {
        Err(NetError::Status {
            status: res.status,
            reason: res.error_text().unwrap_or_default(),
        })
    }
}

/// `/mumble/config` (bearer; 401 without one). Any failure means "no suggestion".
pub async fn mumble_config(http: &Http) -> Result<Value, NetError> {
    config_get(http, "/mumble/config").await
}

/// `/timetracking/config` (bearer; 401 without one).
pub async fn timetracking_config(http: &Http) -> Result<Value, NetError> {
    config_get(http, "/timetracking/config").await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, depth: u8, interlace: u8) -> Vec<u8> {
        let mut b = PNG_SIGNATURE.to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[depth, 6, 0, 0, interlace]);
        b.extend_from_slice(&[0; 4]);
        b
    }

    #[test]
    fn editors_55_the_sheet_gate_in_the_servers_order() {
        let ok = png(48, 128, 8, 0);
        assert_eq!(art::precheck_sheet(&ok, (16, 32)), Ok(()));
        assert_eq!(art::precheck_sheet(b"x", (16, 32)), Err("not a PNG".into()));
        assert_eq!(
            art::precheck_sheet(&png(48, 128, 16, 0), (16, 32)),
            Err("bit depth 16".into())
        );
        assert_eq!(
            art::precheck_sheet(&png(48, 128, 8, 1), (16, 32)),
            Err("interlaced".into())
        );
        assert_eq!(
            art::precheck_sheet(&png(0, 5, 8, 0), (16, 32)),
            Err("empty".into())
        );
        assert_eq!(
            art::precheck_sheet(&png(3, 3, 8, 0), (16, 32)),
            Err("3×3 is not a whole number of 16×32 cells".into())
        );
        assert_eq!(art::precheck_sheet(&ok, (0, 32)), Err("frame 0×32".into()));
        assert_eq!(
            art::precheck_sheet(&png(65 * 16, 32, 8, 0), (16, 32)),
            Err("65 frames per row".into())
        );
        assert_eq!(
            art::precheck_sheet(&png(16, 5 * 32, 8, 0), (16, 32)),
            Err("5 direction rows".into())
        );
        assert_eq!(
            art::precheck_sheet(&png(40000, 40000, 8, 0), (16, 32)),
            Err("40000×40000 is over 393216 pixels".into())
        );
        let big = vec![0u8; art::MAX_SHEET_PNG_BYTES + 1];
        assert_eq!(
            art::precheck_sheet(&big, (16, 32)),
            Err("over 2097152 bytes".into())
        );
    }

    #[test]
    fn editors_55_the_header_gate() {
        assert_eq!(
            art::precheck_header(""),
            Err("missing sheet metadata".into())
        );
        assert_eq!(
            art::precheck_header("{nope"),
            Err("sheet metadata is not JSON".into())
        );
        assert_eq!(
            art::precheck_header("[1]"),
            Err("sheet metadata is not an object".into())
        );
        assert_eq!(
            art::precheck_header(&format!("{{\"name\":\"{}\"}}", "x".repeat(5000))),
            Err("sheet metadata too long".into())
        );
        assert_eq!(art::precheck_header("{\"name\":\"x\"}"), Ok(()));
    }

    #[test]
    fn editors_54_the_header_text_is_json_stringify_of_name_spec_petconfig() {
        assert_eq!(
            art::sheet_header("fixture skin", None, None),
            "{\"name\":\"fixture skin\"}"
        );
        assert_eq!(
            art::sheet_header("a\"b", Some("{\"frame\":{\"w\":16}}"), Some("{\"x\":1}")),
            "{\"name\":\"a\\\"b\",\"spec\":{\"frame\":{\"w\":16}},\"petConfig\":{\"x\":1}}"
        );
    }

    #[test]
    fn editors_65_tv_headers_and_grid() {
        assert_eq!(
            tv::upload_header("t", 32, 24, &[100, 250]),
            "{\"ticket\":\"t\",\"frameW\":32,\"frameH\":24,\"delays\":[100,250]}"
        );
        assert_eq!(tv::clear_header("t"), "{\"ticket\":\"t\"}");
        assert_eq!(tv::grid(32, 24, 2), (64, 24));
        assert_eq!(tv::grid(128, 96, 48), (2048, 288));
        assert_eq!(tv::grid(1000, 10, 3), (2000, 20));
        assert_eq!(tv::precheck_upload(&png(64, 24, 8, 0), 32, 24, 2), Ok(()));
        assert_eq!(
            tv::precheck_upload(&png(32, 16, 8, 0), 32, 24, 2),
            Err("32×16 is not 2 frames of 32×24".into())
        );
        assert_eq!(
            tv::precheck_upload(&png(129, 24, 8, 0), 129, 24, 1),
            Err("frame 129×24".into())
        );
        assert_eq!(
            tv::precheck_upload(&png(32, 24, 8, 0), 32, 24, 0),
            Err("0 frames".into())
        );
    }

    #[test]
    fn http_29_what_the_shell_reads_out_of_the_config_answers() {
        let m =
            mumble_suggestion(&json!({"host":"m.example","port":64739,"channel":"Lobby"})).unwrap();
        assert_eq!(
            (m.host.as_str(), m.port, m.channel.as_deref()),
            ("m.example", 64739, Some("Lobby"))
        );
        let m = mumble_suggestion(&json!({"host":"m.example","port":null,"channel":""})).unwrap();
        assert_eq!((m.port, m.channel), (64738, None));
        assert_eq!(mumble_suggestion(&json!({"host":"","port":1})), None);
        assert_eq!(mumble_suggestion(&json!({"host":null})), None);
        assert_eq!(
            timetracking_base_url(&json!({"baseUrl":"https://t"})).as_deref(),
            Some("https://t")
        );
        assert_eq!(timetracking_base_url(&json!({"baseUrl":null})), None);
    }
}
