use libwebrtc::native::apm::AudioProcessingModule;
fn main() {
    let mut apm = AudioProcessingModule::new(true, true, true, true);
    let mut buf = vec![0i16; 480];
    apm.process_reverse_stream(&mut buf, 48000, 1).unwrap();
    apm.process_stream(&mut buf, 48000, 1).unwrap();
    println!("libwebrtc APM ok");
    let _ = livekit::Room::connect;
    let _ = livekit_net::set_ws_client;
}
