use tao::{event_loop::EventLoop, window::WindowBuilder};
use wry::WebViewBuilder;
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--run") {
        let el = EventLoop::new();
        let w = WindowBuilder::new().build(&el).unwrap();
        let _wv = WebViewBuilder::new().with_url("about:blank").build(&w).unwrap();
    }
}
