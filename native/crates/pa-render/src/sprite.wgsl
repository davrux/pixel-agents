// One pipeline for every sprite. An instance is one quad: four screen-px corners (TL, TR, BR, BL),
// the source rect in normalised texture coordinates (flips already applied by swapping u or v),
// a packed tint and a flags word. Output is PREMULTIPLIED, matching Phaser's ApplyTint:
//   color = texture.rgb / texture.a * tint.rgb;  alpha = texture.a * tint.a;  out = (color * alpha, alpha)
// which, with a premultiplied texture, is (texture.rgb * tint.rgb * tint.a, texture.a * tint.a).

struct Globals {
    size: vec2<f32>,
    _pad: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp_nearest: sampler;
@group(1) @binding(2) var samp_linear: sampler;
// The same picture bound a second time, for the LINEAR sampler: the GL backend cannot pair one
// texture with two samplers, so each sampler gets a binding of its own.
@group(1) @binding(3) var tex_linear: texture_2d<f32>;

struct Inst {
    @location(0) c0: vec2<f32>,
    @location(1) c1: vec2<f32>,
    @location(2) c2: vec2<f32>,
    @location(3) c3: vec2<f32>,
    @location(4) uv: vec4<f32>,
    @location(5) color: vec4<f32>,
    @location(6) flags: u32,
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) flags: u32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Inst) -> VsOut {
    // Two triangles over corners 0 1 2 / 0 2 3.
    var idx = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u);
    let k = idx[vi];
    var p = inst.c0;
    var t = vec2<f32>(inst.uv.x, inst.uv.y);
    if (k == 1u) {
        p = inst.c1;
        t = vec2<f32>(inst.uv.z, inst.uv.y);
    } else if (k == 2u) {
        p = inst.c2;
        t = vec2<f32>(inst.uv.z, inst.uv.w);
    } else if (k == 3u) {
        p = inst.c3;
        t = vec2<f32>(inst.uv.x, inst.uv.w);
    }
    var out: VsOut;
    out.pos = vec4<f32>(p.x / globals.size.x * 2.0 - 1.0, 1.0 - p.y / globals.size.y * 2.0, 0.0, 1.0);
    out.uv = t;
    out.color = inst.color;
    out.flags = inst.flags;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var t: vec4<f32>;
    if ((in.flags & 1u) != 0u) {
        t = textureSampleLevel(tex_linear, samp_linear, in.uv, 0.0);
    } else {
        t = textureSampleLevel(tex, samp_nearest, in.uv, 0.0);
    }
    return vec4<f32>(t.rgb * in.color.rgb * in.color.a, t.a * in.color.a);
}

// ---- the NEAREST blit of the CSS-px offscreen target into the swapchain ---------------------------

struct BlitOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_blit(@builtin(vertex_index) vi: u32) -> BlitOut {
    // One oversized triangle.
    var xy = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    let p = xy[vi];
    var out: BlitOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_blit(in: BlitOut) -> @location(0) vec4<f32> {
    return textureSampleLevel(tex, samp_nearest, in.uv, 0.0);
}

fn srgb_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

// For an sRGB swapchain view: the hardware encodes on write, so decode first and the stored bytes
// equal the offscreen bytes.
@fragment
fn fs_blit_srgb(in: BlitOut) -> @location(0) vec4<f32> {
    let t = textureSampleLevel(tex, samp_nearest, in.uv, 0.0);
    return vec4<f32>(srgb_to_linear(t.r), srgb_to_linear(t.g), srgb_to_linear(t.b), t.a);
}
