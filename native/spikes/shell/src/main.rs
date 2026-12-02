#[cfg(target_os = "linux")]
mod lin {
    use ksni::TrayMethods;
    #[derive(Debug)]
    pub struct T;
    impl ksni::Tray for T {
        fn id(&self) -> String { "pa".into() }
        fn icon_name(&self) -> String { "help-about".into() }
        fn title(&self) -> String { "pa".into() }
    }
    pub async fn tray() { let _ = T.spawn().await; }
    pub async fn portal() {
        use ashpd::desktop::global_shortcuts::GlobalShortcuts;
        let _ = GlobalShortcuts::new().await;
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    use global_hotkey::{GlobalHotKeyManager, hotkey::{Code, HotKey, Modifiers}};
    match GlobalHotKeyManager::new() {
        Ok(m) => { let _ = m.register(HotKey::new(Some(Modifiers::CONTROL), Code::KeyK)); }
        Err(e) => println!("hotkey manager: {e}"),
    }
    #[cfg(target_os = "linux")]
    { println!("portal"); lin::portal().await; let _ = lin::tray; }
}
