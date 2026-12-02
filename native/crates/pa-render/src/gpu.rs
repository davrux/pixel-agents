//! Adapter, device, queue and the objects every texture shares (bind layout, samplers).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::{BackendChoice, RenderError};

/// The four samplers a texture bind group can use.
pub(crate) struct Samplers {
    pub nearest_clamp: wgpu::Sampler,
    pub linear_clamp: wgpu::Sampler,
    pub nearest_repeat: wgpu::Sampler,
    pub linear_repeat: wgpu::Sampler,
}

/// Adapter, device and queue.
pub struct Gpu {
    /// Device.
    pub device: wgpu::Device,
    /// Queue.
    pub queue: wgpu::Queue,
    /// Adapter info (for logs and the perf overlay).
    pub adapter_info: wgpu::AdapterInfo,
    pub(crate) tex_layout: wgpu::BindGroupLayout,
    pub(crate) samplers: Samplers,
    errors: Arc<AtomicU64>,
    error_log: Arc<Mutex<Vec<String>>>,
}

/// An environment override for adapter selection: a case-insensitive substring of the adapter name
/// (`PA_RENDER_ADAPTER=llvmpipe` picks lavapipe in CI, `radv` the local GPU). When set and nothing
/// matches, selection FAILS rather than silently using another adapter.
const ADAPTER_ENV: &str = "PA_RENDER_ADAPTER";

fn backends_for(choice: BackendChoice) -> wgpu::Backends {
    match choice {
        BackendChoice::Primary => {
            wgpu::Backends::VULKAN | wgpu::Backends::METAL | wgpu::Backends::DX12
        }
        BackendChoice::Gl => wgpu::Backends::GL,
    }
}

impl Gpu {
    /// A device with no surface (tests, `--smoke`, the resource oracle). Fails with
    /// [`RenderError::NoAdapter`] when there is no adapter: a headless test must never skip.
    pub fn headless(backend: BackendChoice) -> Result<Gpu, RenderError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = backends_for(backend);
        let instance = wgpu::Instance::new(desc);
        let adapter = pick_adapter(&instance, backend, None)?;
        Self::from_adapter(&adapter)
    }

    /// A device compatible with `surface`.
    pub fn for_surface(
        instance: &wgpu::Instance,
        surface: &wgpu::Surface<'_>,
        backend: BackendChoice,
    ) -> Result<Gpu, RenderError> {
        let adapter = pick_adapter(instance, backend, Some(surface))?;
        Self::from_adapter(&adapter)
    }

    /// How many wgpu errors (validation, out of memory, ...) reached the device's uncaptured-error
    /// handler so far. The handler logs and counts instead of panicking; tests assert it stays 0.
    pub fn error_count(&self) -> u64 {
        self.errors.load(Ordering::Relaxed)
    }

    /// The first (up to 16) uncaptured-error messages, for diagnosis.
    pub fn error_messages(&self) -> Vec<String> {
        self.error_log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    fn from_adapter(adapter: &wgpu::Adapter) -> Result<Gpu, RenderError> {
        let adapter_info = adapter.get_info();
        // Downlevel limits (2048 textures, fewer bindings) are plenty: pages are 1024², the world
        // target is at most a few thousand px, and this keeps the GL backend admissible.
        let required_limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("pa-render"),
            required_features: wgpu::Features::empty(),
            required_limits,
            // The memory lever (gate S1): ask the driver for the smaller of its strategies.
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| RenderError::Device(e.to_string()))?;
        // A validation error must not take the process down: the frame guard (RENDER-47) can only
        // catch panics raised on our own stack, and wgpu's default handler panics on its own.
        let errors = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&errors);
        let error_log = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&error_log);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            counter.fetch_add(1, Ordering::Relaxed);
            tracing::error!(target: "pa_render", "wgpu error: {e}");
            // The first few messages are kept for diagnosis; the count is exact, the log is bounded.
            if let Ok(mut l) = log.lock()
                && l.len() < 16
            {
                l.push(e.to_string());
            }
        }));
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pa-render texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // The picture again, for the LINEAR sampler (GL cannot pair a texture with two samplers).
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let sampler = |label: &str, filter: wgpu::FilterMode, address: wgpu::AddressMode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter: wgpu::MipmapFilterMode::Nearest,
                ..Default::default()
            })
        };
        let samplers = Samplers {
            nearest_clamp: sampler(
                "nearest clamp",
                wgpu::FilterMode::Nearest,
                wgpu::AddressMode::ClampToEdge,
            ),
            linear_clamp: sampler(
                "linear clamp",
                wgpu::FilterMode::Linear,
                wgpu::AddressMode::ClampToEdge,
            ),
            nearest_repeat: sampler(
                "nearest repeat",
                wgpu::FilterMode::Nearest,
                wgpu::AddressMode::Repeat,
            ),
            linear_repeat: sampler(
                "linear repeat",
                wgpu::FilterMode::Linear,
                wgpu::AddressMode::Repeat,
            ),
        };
        Ok(Gpu {
            device,
            queue,
            adapter_info,
            tex_layout,
            samplers,
            errors,
            error_log,
        })
    }
}

fn pick_adapter(
    instance: &wgpu::Instance,
    backend: BackendChoice,
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, RenderError> {
    if let Ok(want) = std::env::var(ADAPTER_ENV) {
        let want = want.to_lowercase();
        if !want.is_empty() {
            let adapters = pollster::block_on(instance.enumerate_adapters(backends_for(backend)));
            return adapters
                .into_iter()
                .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
                .find(|a| a.get_info().name.to_lowercase().contains(&want))
                .ok_or(RenderError::NoAdapter);
        }
    }
    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        force_fallback_adapter: false,
        compatible_surface: surface,
        apply_limit_buckets: false,
    }))
    .map_err(|_| RenderError::NoAdapter)
}
