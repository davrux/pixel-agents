//! Prints what the device pickers would offer on this machine, and what they hide. It lists only:
//! no stream is opened, nothing is played or recorded.
//!
//! `cargo run -p pa-audio --example list_devices`

fn main() {
    let host = cpal::default_host();
    println!("host: {}", host.id().name());
    let shown = pa_audio::device::enumerate(&host, false);
    for (title, list) in [("inputs", &shown.inputs), ("outputs", &shown.outputs)] {
        println!("{title}:");
        for d in list {
            let mark = if d.is_default { " (default)" } else { "" };
            println!("  {}{mark}\n      {}", d.label, d.id);
        }
    }
    let all = pa_audio::device::all_ids(&host);
    println!("all ids the host reports: {}", all.len());
    for id in all {
        if !pa_audio::device::is_listable(&id) {
            println!("  hidden: {id}");
        }
    }
}
