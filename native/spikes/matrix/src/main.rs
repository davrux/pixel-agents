use matrix_sdk::{Client, config::SyncSettings, encryption::recovery::RecoveryState};
use matrix_sdk_ui::timeline::TimelineBuilder;

#[allow(dead_code)]
async fn spike() -> anyhow_free::R {
    let client = Client::builder()
        .server_name_or_homeserver_url("https://example.invalid")
        .sqlite_store("/tmp/none", Some("pw"))
        .build().await?;
    client.matrix_auth().login_username("u", "p").send().await?;
    let _ = client.encryption().recovery().state() == RecoveryState::Enabled;
    let _ = client.sync_once(SyncSettings::default()).await?;
    if let Some(room) = client.get_room(matrix_sdk::ruma::room_id!("!a:b")) {
        let _t = TimelineBuilder::new(&room).build().await?;
    }
    Ok(())
}
mod anyhow_free { pub type R = Result<(), Box<dyn std::error::Error>>; }
fn main() { let _ = spike; }
