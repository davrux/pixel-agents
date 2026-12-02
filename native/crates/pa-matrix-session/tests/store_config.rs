//! The low-memory store configuration opens the files the SDK's default one wrote, and back.
//! Only runtime pragmas and the pool size differ between the two, but an encrypted store that
//! fails to open would sign the owner out of their devices, so it is pinned (work package B).

use matrix_sdk::authentication::matrix::MatrixSession;
use matrix_sdk::test_utils::mocks::MatrixMockServer;
use matrix_sdk::{Client, SessionMeta, SessionTokens};
use pa_matrix_session::engine::low_memory_store_config;

const PASS: &str = "a store passphrase";

enum Cfg {
    Default,
    LowMemory,
}

async fn open(server: &MatrixMockServer, dir: &std::path::Path, cfg: Cfg) -> Client {
    let b = Client::builder().homeserver_url(server.uri());
    let b = match cfg {
        Cfg::Default => b.sqlite_store(dir, Some(PASS)),
        Cfg::LowMemory => b.sqlite_store_with_config_and_cache_path(
            low_memory_store_config(dir, PASS),
            None::<&std::path::Path>,
        ),
    };
    let c = b.build().await.expect("the store opens");
    c.restore_session(MatrixSession {
        meta: SessionMeta {
            user_id: "@a:localhost".try_into().unwrap(),
            device_id: "DEV".into(),
        },
        tokens: SessionTokens {
            access_token: "t".into(),
            refresh_token: None,
        },
    })
    .await
    .expect("session restores");
    c
}

async fn round_trip(first: Cfg, second: Cfg, tag: &str) {
    let server = MatrixMockServer::new().await;
    let dir = std::env::temp_dir().join(format!("pa-mxs-storecfg-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let c = open(&server, &dir, first).await;
    // Crypto store: the device's identity key is generated once and must come back identical.
    let key = c.encryption().ed25519_key().await.expect("device key");
    // State store: a value written by the first configuration.
    c.state_store()
        .set_kv_data(
            matrix_sdk::store::StateStoreDataKey::SyncToken,
            matrix_sdk::store::StateStoreDataValue::SyncToken("s1".into()),
        )
        .await
        .unwrap();
    drop(c);

    let c = open(&server, &dir, second).await;
    assert_eq!(c.encryption().ed25519_key().await, Some(key));
    let token = c
        .state_store()
        .get_kv_data(matrix_sdk::store::StateStoreDataKey::SyncToken)
        .await
        .unwrap()
        .and_then(|v| v.into_sync_token());
    assert_eq!(token.as_deref(), Some("s1"));
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_sdk_default_store_reopens_with_the_low_memory_configuration() {
    round_trip(Cfg::Default, Cfg::LowMemory, "fwd").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_low_memory_store_reopens_with_the_sdk_default() {
    round_trip(Cfg::LowMemory, Cfg::Default, "rev").await;
}
