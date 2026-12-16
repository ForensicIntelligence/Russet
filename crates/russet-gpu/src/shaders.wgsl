// Russet Universal WGSL Compute Shaders
// Runs natively across Apple Metal, NVIDIA/AMD/Intel Vulkan, Windows DirectX 12, OpenGL, and WebGPU.
// All kernels preserve Photoshop 2026 (27.2.0) integer quantization & rounding rules bit-for-bit.

struct PixelMeta {
    count: u32,
    p0: u32,
    p1: u32,
    p2: u32,
};

struct BlackWhiteParams {
    count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
    wr: f32,
    wy: f32,
    wg: f32,
    wc: f32,
    wb: f32,
    wm: f32,
    _pad3: f32,
    _pad4: f32,
};

@group(0) @binding(0) var<storage, read_write> dst_pixels: array<u32>;
@group(0) @binding(1) var<storage, read> src_pixels: array<u32>;
@group(0) @binding(2) var<uniform> pixel_meta: PixelMeta;
@group(0) @binding(3) var<uniform> bw: BlackWhiteParams;

fn pack_rgba8(r: u32, g: u32, b: u32, a: u32) -> u32 {
    return (r & 255u) | ((g & 255u) << 8u) | ((b & 255u) << 16u) | ((a & 255u) << 24u);
}

@compute @workgroup_size(256)
fn invert_rgba8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = gid.x + gid.y * (num_wg.x * 256u);
    if (idx >= pixel_meta.count) {
        return;
    }
    let px = dst_pixels[idx];
    let r = 255u - (px & 255u);
    let g = 255u - ((px >> 8u) & 255u);
    let b = 255u - ((px >> 16u) & 255u);
    let a = (px >> 24u) & 255u;
    dst_pixels[idx] = pack_rgba8(r, g, b, a);
}

@compute @workgroup_size(256)
fn black_white_6ch_rgba8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = gid.x + gid.y * (num_wg.x * 256u);
    if (idx >= bw.count) {
        return;
    }
    let px = dst_pixels[idx];
    let r = f32(px & 255u);
    let g = f32((px >> 8u) & 255u);
    let b = f32((px >> 16u) & 255u);
    let a = (px >> 24u) & 255u;

    var min_c: f32;
    var mid_c: f32;
    var max_c: f32;
    var w_pri: f32;
    var w_sec: f32;

    if (r >= g && g >= b) {
        min_c = b; mid_c = g; max_c = r; w_pri = bw.wr; w_sec = bw.wy;
    } else if (g >= r && r >= b) {
        min_c = b; mid_c = r; max_c = g; w_pri = bw.wg; w_sec = bw.wy;
    } else if (g >= b && b >= r) {
        min_c = r; mid_c = b; max_c = g; w_pri = bw.wg; w_sec = bw.wc;
    } else if (b >= g && g >= r) {
        min_c = r; mid_c = g; max_c = b; w_pri = bw.wb; w_sec = bw.wc;
    } else if (b >= r && r >= g) {
        min_c = g; mid_c = r; max_c = b; w_pri = bw.wb; w_sec = bw.wm;
    } else {
        min_c = g; mid_c = b; max_c = r; w_pri = bw.wr; w_sec = bw.wm;
    }

    let gray = min_c + (mid_c - min_c) * w_sec + (max_c - mid_c) * w_pri;
    let out = u32(floor(clamp(gray, 0.0, 255.0) + 0.5));
    dst_pixels[idx] = pack_rgba8(out, out, out, a);
}

fn blend_ch(mode: u32, d: u32, s: u32) -> u32 {
    switch (mode) {
        case 0u: { return s; } // Normal
        case 1u: { return (d * s + 127u) / 255u; } // Multiply
        case 2u: { return 255u - ((255u - d) * (255u - s) + 127u) / 255u; } // Screen
        case 3u: { // Overlay
            if (d < 128u) {
                return min(255u, (2u * d * s + 127u) / 255u);
            } else {
                return 255u - min(255u, (2u * (255u - d) * (255u - s) + 127u) / 255u);
            }
        }
        case 4u: { return min(d, s); } // Darken
        case 5u: { return max(d, s); } // Lighten
        default: { return s; }
    }
}

// pixel_meta.p0 = blend mode u32, pixel_meta.p1 = opacity_work (0..=255)
@compute @workgroup_size(256)
fn blend_rgba8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = gid.x + gid.y * (num_wg.x * 256u);
    if (idx >= pixel_meta.count) {
        return;
    }
    let op_work = pixel_meta.p1;
    if (op_work == 0u) {
        return;
    }
    let spx = src_pixels[idx];
    let sa_raw = (spx >> 24u) & 255u;
    if (sa_raw == 0u) {
        return;
    }
    let sa = (sa_raw * op_work + 127u) / 255u;
    if (sa == 0u) {
        return;
    }
    let sr = spx & 255u;
    let sg = (spx >> 8u) & 255u;
    let sb = (spx >> 16u) & 255u;

    let dpx = dst_pixels[idx];
    let ba = (dpx >> 24u) & 255u;
    if (ba == 0u) {
        dst_pixels[idx] = pack_rgba8(sr, sg, sb, sa);
        return;
    }
    let dr = dpx & 255u;
    let dg = (dpx >> 8u) & 255u;
    let db = (dpx >> 16u) & 255u;

    let br = blend_ch(pixel_meta.p0, dr, sr);
    let bg = blend_ch(pixel_meta.p0, dg, sg);
    let bb = blend_ch(pixel_meta.p0, db, sb);

    if (ba == 255u) {
        let inv_sa = 255u - sa;
        let or_ = (br * sa + dr * inv_sa + 127u) / 255u;
        let og_ = (bg * sa + dg * inv_sa + 127u) / 255u;
        let ob_ = (bb * sa + db * inv_sa + 127u) / 255u;
        dst_pixels[idx] = pack_rgba8(or_, og_, ob_, 255u);
    } else {
        let oa = sa + ba - (ba * sa + 127u) / 255u;
        if (oa == 0u) {
            dst_pixels[idx] = 0u;
        } else {
            let inv_sa = 255u - sa;
            let ratio = (ba * 255u + oa / 2u) / oa;
            let inv_ratio = 255u - ratio;
            let c1r = (dr * inv_sa + br * sa + 127u) / 255u;
            let c1g = (dg * inv_sa + bg * sa + 127u) / 255u;
            let c1b = (db * inv_sa + bb * sa + 127u) / 255u;
            let or_ = min(255u, (sr * inv_ratio + c1r * ratio + 127u) / 255u);
            let og_ = min(255u, (sg * inv_ratio + c1g * ratio + 127u) / 255u);
            let ob_ = min(255u, (sb * inv_ratio + c1b * ratio + 127u) / 255u);
            dst_pixels[idx] = pack_rgba8(or_, og_, ob_, oa);
        }
    }
}
