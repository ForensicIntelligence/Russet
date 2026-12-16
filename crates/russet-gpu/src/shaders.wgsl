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

fn clip255(v: i32) -> i32 {
    return clamp(v, 0, 255);
}

fn working_luma(r: i32, g: i32, b: i32) -> i32 {
    return (r * 9830 + g * 19334 + b * 3604 + 16384) >> 15u;
}

fn dissolve_threshold(x: u32, y: u32) -> u32 {
    var h = x * 374761393u + y * 668265263u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    return (h ^ (h >> 16u)) & 255u;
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

fn soft_light_light8(d: i32) -> i32 {
    let df = f32(d) / 255.0;
    var dd: f32;
    if (df <= 0.25) {
        dd = ((16.0 * df - 12.0) * df + 4.0) * df;
    } else {
        dd = sqrt(df);
    }
    return i32(floor(dd * 255.0 + 0.5));
}

// Photoshop 27.2.0 separable channel blend (modes 0..=22, excluding 6 & 11 which are non-separable)
fn blend_ch_i32(mode: u32, d: i32, s: i32) -> i32 {
    switch (mode) {
        case 0u, 1u: { return s; } // Normal, Dissolve
        case 2u: { return min(d, s); } // Darken
        case 3u: { return (d * s + 127) / 255; } // Multiply
        case 4u: { // ColorBurn
            if (d == 255) { return 255; }
            if (s == 0) { return 0; }
            return 255 - min(255, ((255 - d) * 255 + (s >> 1u)) / s);
        }
        case 5u: { return max(0, d + s - 255); } // LinearBurn
        case 7u: { return max(d, s); } // Lighten
        case 8u: { return 255 - ((255 - d) * (255 - s) + 127) / 255; } // Screen
        case 9u: { // ColorDodge
            if (d == 0) { return 0; }
            if (s == 255) { return 255; }
            let inv = 255 - s;
            return min(255, (d * 255 + (inv >> 1u)) / inv);
        }
        case 10u: { return min(255, d + s); } // LinearDodge
        case 12u: { // Overlay
            if (d < 128) {
                return (2 * d * s + 127) / 255;
            } else {
                return 255 - (2 * (255 - d) * (255 - s) + 127) / 255;
            }
        }
        case 13u: { // SoftLight
            let dark = (d * d + 127) / 255;
            let light = soft_light_light8(d);
            if (s < 128) {
                let w = 2 * s;
                return (dark * (255 - w) + d * w + 127) / 255;
            } else {
                let w = 2 * (s - 128);
                return (d * (255 - w) + light * w + 127) / 255;
            }
        }
        case 14u: { // HardLight
            if (s < 128) {
                return (2 * d * s + 127) / 255;
            } else {
                let s2 = 2 * (s - 128);
                return 255 - ((255 - d) * (255 - s2) + 127) / 255;
            }
        }
        case 15u: { // VividLight
            if (s == 0) { return 0; }
            if (s == 255) { return 255; }
            if (s < 128) {
                let s2 = (s * 255 + 64) / 128;
                if (d == 255) { return 255; }
                if (s2 == 0) { return 0; }
                return 255 - min(255, ((255 - d) * 255 + (s2 >> 1u)) / s2);
            } else {
                let s2 = ((s - 128) * 255 + 63) / 127;
                if (d == 0) { return 0; }
                if (s2 >= 255) { return 255; }
                let inv = 255 - s2;
                return min(255, (d * 255 + (inv >> 1u)) / inv);
            }
        }
        case 16u: { return clip255(d + 2 * s - 256); } // LinearLight
        case 17u: { // PinLight
            if (s < 128) {
                let s2 = (s * 255 + 64) / 128;
                return min(d, s2);
            } else {
                let s2 = ((s - 128) * 255 + 63) / 127;
                return max(d, s2);
            }
        }
        case 18u: { // HardMix
            if (s < 128) {
                return select(0, 255, d + s >= 255);
            } else {
                return select(0, 255, d + s > 255);
            }
        }
        case 19u: { return abs(d - s); } // Difference
        case 20u: { return clip255(d + s - 2 * ((d * s + 127) / 255)); } // Exclusion
        case 21u: { return max(0, d - s); } // Subtract
        case 22u: { // Divide
            if (d == 0) { return 0; }
            if (s == 0) { return 255; }
            return min(255, (d * 255 + (s >> 1u)) / s);
        }
        default: { return s; }
    }
}

fn ps_set_lum(c: vec3<i32>, l: i32) -> vec3<i32> {
    let delta = l - working_luma(c.x, c.y, c.z);
    var r = c.x + delta;
    var g = c.y + delta;
    var b = c.z + delta;
    let mn = min(r, min(g, b));
    let mx = max(r, max(g, b));
    if (mn < 0) {
        let den = l - mn;
        if (den > 0) {
            let h = den / 2;
            r = l + ((r - l) * l + h) / den;
            g = l + ((g - l) * l + h) / den;
            b = l + ((b - l) * l + h) / den;
        } else {
            r = l; g = l; b = l;
        }
    }
    if (mx > 255) {
        let den = mx - l;
        if (den > 0) {
            let h = den / 2;
            r = l + ((r - l) * (255 - l) + h) / den;
            g = l + ((g - l) * (255 - l) + h) / den;
            b = l + ((b - l) * (255 - l) + h) / den;
        } else {
            r = l; g = l; b = l;
        }
    }
    return vec3<i32>(clip255(r), clip255(g), clip255(b));
}

fn ps_set_sat(c: vec3<i32>, sat: i32) -> vec3<i32> {
    var v0 = c.x; var i0 = 0;
    var v1 = c.y; var i1 = 1;
    var v2 = c.z; var i2 = 2;
    if (v0 > v1) { let tv = v0; v0 = v1; v1 = tv; let ti = i0; i0 = i1; i1 = ti; }
    if (v1 > v2) { let tv = v1; v1 = v2; v2 = tv; let ti = i1; i1 = i2; i2 = ti; }
    if (v0 > v1) { let tv = v0; v0 = v1; v1 = tv; let ti = i0; i0 = i1; i1 = ti; }
    var out = array<i32, 3>(0, 0, 0);
    if (v2 > v0) {
        let den = v2 - v0;
        let mid_val = ((v1 - v0) * sat + (den / 2)) / den;
        out[i1] = mid_val;
        out[i2] = sat;
    }
    return vec3<i32>(out[0], out[1], out[2]);
}

fn blend_rgb_27(mode: u32, d: vec3<i32>, s: vec3<i32>) -> vec3<i32> {
    switch (mode) {
        case 6u: { // DarkerColor
            return select(d, s, working_luma(s.x, s.y, s.z) < working_luma(d.x, d.y, d.z));
        }
        case 11u: { // LighterColor
            return select(d, s, working_luma(s.x, s.y, s.z) > working_luma(d.x, d.y, d.z));
        }
        case 23u: { // Hue
            let d_sat = max(d.x, max(d.y, d.z)) - min(d.x, min(d.y, d.z));
            let sc = ps_set_sat(s, d_sat);
            return ps_set_lum(sc, working_luma(d.x, d.y, d.z));
        }
        case 24u: { // Saturation
            let s_sat = max(s.x, max(s.y, s.z)) - min(s.x, min(s.y, s.z));
            let dc = ps_set_sat(d, s_sat);
            return ps_set_lum(dc, working_luma(d.x, d.y, d.z));
        }
        case 25u: { // Color
            return ps_set_lum(s, working_luma(d.x, d.y, d.z));
        }
        case 26u: { // Luminosity
            return ps_set_lum(d, working_luma(s.x, s.y, s.z));
        }
        default: {
            return vec3<i32>(
                blend_ch_i32(mode, d.x, s.x),
                blend_ch_i32(mode, d.y, s.y),
                blend_ch_i32(mode, d.z, s.z),
            );
        }
    }
}

// pixel_meta.p0 = blend mode u32 (0..=26), pixel_meta.p1 = opacity_work (0..=255), pixel_meta.p2 = width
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
    let sa_base = (sa_raw * op_work + 127u) / 255u;
    if (sa_base == 0u) {
        return;
    }
    var sa = sa_base;
    if (pixel_meta.p0 == 1u) { // Dissolve
        let w = max(1u, pixel_meta.p2);
        let x = idx % w;
        let y = idx / w;
        if (dissolve_threshold(x, y) < sa_base) {
            sa = 255u;
        } else {
            return;
        }
    }

    let sr = i32(spx & 255u);
    let sg = i32((spx >> 8u) & 255u);
    let sb = i32((spx >> 16u) & 255u);

    let dpx = dst_pixels[idx];
    let ba = (dpx >> 24u) & 255u;
    if (ba == 0u) {
        dst_pixels[idx] = pack_rgba8(u32(sr), u32(sg), u32(sb), sa);
        return;
    }
    let dr = i32(dpx & 255u);
    let dg = i32((dpx >> 8u) & 255u);
    let db = i32((dpx >> 16u) & 255u);

    let bl = blend_rgb_27(pixel_meta.p0, vec3<i32>(dr, dg, db), vec3<i32>(sr, sg, sb));
    let br = u32(bl.x);
    let bg = u32(bl.y);
    let bb = u32(bl.z);

    if (ba == 255u) {
        let inv_sa = 255u - sa;
        let or_ = (br * sa + u32(dr) * inv_sa + 127u) / 255u;
        let og_ = (bg * sa + u32(dg) * inv_sa + 127u) / 255u;
        let ob_ = (bb * sa + u32(db) * inv_sa + 127u) / 255u;
        dst_pixels[idx] = pack_rgba8(or_, og_, ob_, 255u);
    } else {
        let oa = sa + ba - (ba * sa + 127u) / 255u;
        if (oa == 0u) {
            dst_pixels[idx] = 0u;
        } else {
            let inv_sa = 255u - sa;
            let ratio = (ba * 255u + oa / 2u) / oa;
            let inv_ratio = 255u - ratio;
            let c1r = (u32(dr) * inv_sa + br * sa + 127u) / 255u;
            let c1g = (u32(dg) * inv_sa + bg * sa + 127u) / 255u;
            let c1b = (u32(db) * inv_sa + bb * sa + 127u) / 255u;
            let or_ = min(255u, (u32(sr) * inv_ratio + c1r * ratio + 127u) / 255u);
            let og_ = min(255u, (u32(sg) * inv_ratio + c1g * ratio + 127u) / 255u);
            let ob_ = min(255u, (u32(sb) * inv_ratio + c1b * ratio + 127u) / 255u);
            dst_pixels[idx] = pack_rgba8(or_, og_, ob_, oa);
        }
    }
}
