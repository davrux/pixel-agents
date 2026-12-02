use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

struct App { window: Option<std::sync::Arc<Window>>, ctx: egui::Context }
impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.window = Some(std::sync::Arc::new(el.create_window(Window::default_attributes()).unwrap()));
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50)));
    }
    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        if let WindowEvent::Occluded(_) = ev {}
        let _ = &self.ctx;
    }
}

fn wgpu_bits() {
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let ads = pollster_block(inst.enumerate_adapters(wgpu::Backends::all()));
    for a in ads { let i = a.get_info(); println!("adapter {:?} {:?} {}", i.backend, i.device_type, i.name); }
    let _ = egui_wgpu::RendererOptions::default();
}

const TXT: &str = "hello \u{05e9}\u{05dc}\u{05d5}\u{05dd} 😀";
fn text_bits() {
    let mut font_cx = parley::FontContext::new();
    let mut layout_cx: parley::LayoutContext<[u8; 4]> = parley::LayoutContext::new();
    let mut b = layout_cx.ranged_builder(&mut font_cx, TXT, 1.0, true);
    b.push_default(parley::StyleProperty::FontSize(16.0));
    let mut layout: parley::Layout<[u8; 4]> = b.build(TXT);
    layout.break_all_lines(Some(100.0));
    let _sc = swash::scale::ScaleContext::new();
}

fn main() {
    wgpu_bits();
    text_bits();
    let _ = egui_winit::State::new;
    if std::env::args().nth(1).as_deref() == Some("--window") {
        let el = EventLoop::new().unwrap();
        let mut app = App { window: None, ctx: egui::Context::default() };
        el.run_app(&mut app).unwrap();
    }
}

#[cfg(test)]
mod t {
    #[test]
    fn kittest() {
        let mut h = egui_kittest::Harness::new_ui(|ui| { ui.label("hi"); });
        h.run();
    }
}

fn pollster_block<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut f = Box::pin(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop { if let Poll::Ready(v) = f.as_mut().poll(&mut cx) { return v; } std::thread::sleep(Duration::from_millis(1)); }
}
