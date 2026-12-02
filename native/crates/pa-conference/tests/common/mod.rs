//! Helpers of the live tests: a JWT minter for the dev key pair (the SFU's admin API and a raw
//! third participant), an event log that several assertions can scan, and a few signals.
#![allow(dead_code, clippy::field_reassign_with_default)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use pa_audio::{AudioEngine, EngineConfig, NoiseFilter};
use pa_conference::{
    Call, CallEvent, CallHandle, CallOptions, EventRx, SyntheticCamera, SyntheticScreen,
    TokenReply, capture::CameraBackend, capture::ScreenBackend,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn hmac_sha256(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut k = key.to_vec();
    if k.len() > 64 {
        k = Sha256::digest(&k).to_vec();
    }
    k.resize(64, 0);
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(inner.finalize());
    outer.finalize().to_vec()
}

/// A HS256 JWT over `claims` signed with the `devkey` / `secret` pair of `livekit-server --dev`.
pub fn dev_jwt(claims: serde_json::Value) -> String {
    let enc = |v: &[u8]| URL_SAFE_NO_PAD.encode(v);
    let head = enc(br#"{"alg":"HS256","typ":"JWT"}"#);
    let body = enc(claims.to_string().as_bytes());
    let signing = format!("{head}.{body}");
    let sig = enc(&hmac_sha256(b"secret", signing.as_bytes()));
    format!("{signing}.{sig}")
}

pub fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A token of the shape the world server mints (`mintVoiceToken`), for a participant of the test's
/// own (the raw sender that writes packets a real client never would).
pub fn join_token(identity: &str, name: &str, room: &str, ttl_s: u64) -> String {
    dev_jwt(serde_json::json!({
        "iss": "devkey", "sub": identity, "name": name,
        "nbf": now_s() - 10, "exp": now_s() + ttl_s,
        "video": {"roomJoin": true, "room": room, "canPublish": true, "canSubscribe": true, "canUpdateOwnMetadata": true}
    }))
}

/// The claims of a JWT (no signature check: the SFU does that).
pub fn claims(jwt: &str) -> serde_json::Value {
    let body = jwt.split('.').nth(1).expect("a JWT has three parts");
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).expect("base64url")).expect("json claims")
}

/// A twirp call to the SFU's room service as an admin of `room`.
pub async fn twirp(
    base: &str,
    method: &str,
    room: &str,
    body: serde_json::Value,
) -> serde_json::Value {
    let jwt = dev_jwt(serde_json::json!({
        "iss": "devkey", "sub": "admin", "nbf": now_s() - 10, "exp": now_s() + 600,
        "video": {"roomAdmin": true, "roomList": true, "room": room}
    }));
    let http = livekit_net::http_client().expect("transports registered");
    let r = http
        .request(
            livekit_net::HttpMethod::Post,
            format!("{base}/twirp/livekit.RoomService/{method}"),
            vec![
                livekit_net::Header {
                    name: "authorization".into(),
                    value: format!("Bearer {jwt}"),
                },
                livekit_net::Header {
                    name: "content-type".into(),
                    value: "application/json".into(),
                },
            ],
            Some(body.to_string().into_bytes()),
        )
        .await
        .expect("twirp request");
    assert_eq!(
        r.status,
        200,
        "{method}: {}",
        String::from_utf8_lossy(&r.body)
    );
    serde_json::from_slice(&r.body).expect("twirp json")
}

/// Everything a call's event stream said, scannable more than once.
#[derive(Clone, Default)]
pub struct EventLog {
    log: Arc<Mutex<Vec<CallEvent>>>,
}

impl EventLog {
    pub fn collect(mut rx: EventRx<CallEvent>) -> Self {
        let me = Self::default();
        let log = me.log.clone();
        tokio::spawn(async move {
            while let Some(e) = rx.recv().await {
                log.lock().unwrap().push(e);
            }
        });
        me
    }

    pub fn len(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    pub fn snapshot(&self) -> Vec<CallEvent> {
        self.log.lock().unwrap().clone()
    }

    /// Waits until an event at or after `from` satisfies `f`; returns its index.
    pub async fn wait(
        &self,
        from: usize,
        secs: u64,
        f: impl Fn(&CallEvent) -> bool,
    ) -> Option<usize> {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            {
                let g = self.log.lock().unwrap();
                if let Some(i) = g
                    .iter()
                    .enumerate()
                    .skip(from)
                    .find(|(_, e)| f(e))
                    .map(|(i, _)| i)
                {
                    return Some(i);
                }
            }
            if Instant::now() >= end {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    /// The last event matching `f`.
    pub fn last<T>(&self, f: impl Fn(&CallEvent) -> Option<T>) -> Option<T> {
        self.log.lock().unwrap().iter().rev().find_map(f)
    }
}

/// Polls `f` until it returns something.
pub async fn eventually<T>(secs: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() >= end {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A tone with a 4 Hz amplitude wobble, so a noise suppressor does not take it for stationary noise.
pub fn speechy_tone(samples: usize, start: usize) -> Vec<f32> {
    (0..samples)
        .map(|i| {
            let t = (start + i) as f32 / 48_000.0;
            let env = 0.55 + 0.45 * (2.0 * std::f32::consts::PI * 4.0 * t).sin();
            0.4 * env * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
        })
        .collect()
}

pub struct Client {
    pub name: String,
    pub identity: String,
    pub call: CallHandle,
    pub log: EventLog,
    pub audio: pa_audio::EngineHandle,
}

pub fn start(tok: &Value, video: bool, custom: impl FnOnce(&mut CallOptions)) -> Client {
    let jwt = tok["token"].as_str().expect("token").to_owned();
    let c = claims(&jwt);
    let identity = c["sub"].as_str().expect("identity").to_owned();
    let name = c["name"].as_str().unwrap_or(&identity).to_owned();
    let (audio, _events) = AudioEngine::start(EngineConfig {
        null_devices: true,
        ..Default::default()
    })
    .expect("null audio engine");
    audio.capture().set_noise_filter(NoiseFilter::Off);
    let mut opts = CallOptions::default();
    opts.camera = Some(Arc::new(SyntheticCamera) as Arc<dyn CameraBackend>);
    opts.screen = Some(Arc::new(SyntheticScreen {
        width: 1920,
        height: 1080,
    }) as Arc<dyn ScreenBackend>);
    custom(&mut opts);
    let reply = TokenReply {
        url: tok["url"].as_str().expect("url").to_owned(),
        token: jwt,
        room: tok["room"].as_str().unwrap_or_default().to_owned(),
        video,
        source: String::new(),
        key: None,
    };
    let (call, ev) = Call::connect(reply, &audio, opts).expect("connect starts");
    Client {
        name,
        identity,
        call,
        log: EventLog::collect(ev),
        audio,
    }
}

pub fn state_is(f: impl Fn(&pa_conference::CallState) -> bool) -> impl Fn(&CallEvent) -> bool {
    move |e| matches!(e, CallEvent::State(s) if f(s))
}

pub fn participants(log: &EventLog) -> Vec<pa_conference::Participant> {
    log.last(|e| match e {
        CallEvent::Participants(p) => Some(p.clone()),
        _ => None,
    })
    .unwrap_or_default()
}
