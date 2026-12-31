// Russet Universal WGSL Filter, Toning, Blur, Motion Blur, Surface Blur, Mosaic & Distortion Shaders.
// Runs natively across Apple Metal, NVIDIA/AMD/Intel Vulkan, Windows DirectX 12, OpenGL, and WebGPU.
// Uses a unified 5-binding compute layout so multi-pass chains (Gaussian Blur, USM, High Pass,
// 3-Pass Keys-Shear Motion Blur, 2-Pass Mosaic) stay 100% GPU-resident in one CommandEncoder submit.

struct FilterUniform {
    // 8 x i32 (32 bytes)
    i0: i32, i1: i32, i2: i32, i3: i32,
    i4: i32, i5: i32, i6: i32, i7: i32,
    // 24 x f32 (96 bytes) — plenty for Photo Filter 3x3 + inv 3x3 + sc + Vibrance + Distort params
    fp0: f32, fp1: f32, fp2: f32, fp3: f32,
    fp4: f32, fp5: f32, fp6: f32, fp7: f32,
    fp8: f32, fp9: f32, fp10: f32, fp11: f32,
    fp12: f32, fp13: f32, fp14: f32, fp15: f32,
    fp16: f32, fp17: f32, fp18: f32, fp19: f32,
    fp20: f32, fp21: f32, fp22: f32, fp23: f32,
};

// Binding 0: primary read-write storage buffer (packed u32 RGBA8 or vec4<i32> reinterpreted as 4 x i32)
// Binding 1: secondary read-only storage buffer (packed u32 RGBA8 or 4 x i32)
// Binding 2: auxiliary read-only f32 table (s2l/l2s LUTs, motion shifts, twirl trig pairs)
// Binding 3: auxiliary read-only i32 table (RGB8 LUTs, FIR kernel weights)
// Binding 4: FilterUniform parameters
@group(0) @binding(0) var<storage, read_write> buf_dst: array<u32>;
@group(0) @binding(1) var<storage, read> buf_src: array<u32>;
@group(0) @binding(2) var<storage, read> aux_f32: array<f32>;
@group(0) @binding(3) var<storage, read> aux_i32: array<i32>;
@group(0) @binding(4) var<uniform> params: FilterUniform;

fn pack_u8_4(r: i32, g: i32, b: i32, a: i32) -> u32 {
    let ru = u32(clamp(r, 0, 255));
    let gu = u32(clamp(g, 0, 255));
    let bu = u32(clamp(b, 0, 255));
    let au = u32(clamp(a, 0, 255));
    return ru | (gu << 8u) | (bu << 16u) | (au << 24u);
}

fn unpack_u8_4(px: u32) -> vec4<i32> {
    return vec4<i32>(
        i32(px & 255u),
        i32((px >> 8u) & 255u),
        i32((px >> 16u) & 255u),
        i32((px >> 24u) & 255u),
    );
}

fn load_i32_4_src(pixel_idx: i32) -> vec4<i32> {
    let base = u32(pixel_idx) * 4u;
    return vec4<i32>(
        bitcast<i32>(buf_src[base]),
        bitcast<i32>(buf_src[base + 1u]),
        bitcast<i32>(buf_src[base + 2u]),
        bitcast<i32>(buf_src[base + 3u]),
    );
}

fn store_i32_4_dst(pixel_idx: i32, v: vec4<i32>) {
    let base = u32(pixel_idx) * 4u;
    buf_dst[base] = bitcast<u32>(v.x);
    buf_dst[base + 1u] = bitcast<u32>(v.y);
    buf_dst[base + 2u] = bitcast<u32>(v.z);
    buf_dst[base + 3u] = bitcast<u32>(v.w);
}

fn linear_idx_1d(gid: vec3<u32>, num_wg: vec3<u32>) -> u32 {
    return gid.x + gid.y * (num_wg.x * 256u);
}

fn l2s_lookup(offset: u32, y: f32) -> f32 {
    if (y <= 0.0) { return 0.0; }
    if (y >= 1.0) { return 1.0; }
    let pos = y * 4096.0;
    let idx = u32(floor(pos));
    if (idx >= 4096u) { return aux_f32[offset + 4096u]; }
    let frac = pos - f32(idx);
    return aux_f32[offset + idx] * (1.0 - frac) + aux_f32[offset + idx + 1u] * frac;
}

fn working_luma_255(r: i32, g: i32, b: i32) -> i32 {
    return (r * 9830 + g * 19334 + b * 3604 + 16384) >> 15u;
}

// ---------------------------------------------------------------------------
// 1. 3-Channel RGB8 LUT (Levels, Curves, Color Balance, Brightness/Contrast)
// params.i0 = count; aux_i32[0..256] = rLUT, [256..512] = gLUT, [512..768] = bLUT
// ---------------------------------------------------------------------------
@compute @workgroup_size(256)
fn lut_rgb8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let p = unpack_u8_4(buf_dst[idx]);
    let r = aux_i32[u32(p.x)];
    let g = aux_i32[256u + u32(p.y)];
    let b = aux_i32[512u + u32(p.z)];
    buf_dst[idx] = pack_u8_4(r, g, b, p.w);
}

// ---------------------------------------------------------------------------
// 2. Vibrance & Saturation (Linear sRGB + Skin-Tone Protection + ProPhoto-Y)
// params.i0 = count, params.i1 = hasSat, params.f0 = vib, params.f1 = satScale
// aux_f32[0..256] = s2l, aux_f32[256..4353] = l2s (4097 entries)
// ---------------------------------------------------------------------------
@compute @workgroup_size(256)
fn vibrance_rgb8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let p = unpack_u8_4(buf_dst[idx]);
    var r = aux_f32[u32(p.x)];
    var g = aux_f32[u32(p.y)];
    var b = aux_f32[u32(p.z)];
    let v = params.fp0;
    if (abs(v) > 1e-6) {
        let mx = max(r, max(g, b));
        let mn = min(r, min(g, b));
        let d = mx - mn;
        if (d > 1e-7 && mx > 1e-7) {
            let s0 = d / mx;
            let t_sh = min(1.0, 16.0 * mx);
            let shad = t_sh * (2.0 - t_sh);
            var s1: f32;
            var mx1: f32;
            if (v > 0.0) {
                var hue_skin = 0.0;
                if (mx == r) {
                    if (g >= b) {
                        let t = (g - b) / d;
                        hue_skin = select(max(0.0, (0.75 - t) / 0.25), 1.0, t <= 0.5);
                    } else {
                        let t = (b - g) / d;
                        hue_skin = max(0.0, 1.0 - t);
                    }
                }
                let skin = hue_skin * (1.0 - s0 * s0);
                let v_eff = v * (1.0 - (1.0 - v) * skin);
                let a = (5.0 / 6.0) * v_eff * shad * (1.0 - (17.0 / 35.0) * skin);
                let inv_k = max(1e-6, 1.0 - a * (1.0 - mn));
                s1 = d / (d + inv_k * mn);
                let u = s0 * (1.0 - s0);
                mx1 = min(1.0, mx * (1.0 + 0.5 * v_eff * shad * (1.0 - mx) * u * (1.0 - 0.5 * u)));
            } else {
                let u = s0 * (1.0 - s0);
                s1 = max(0.0, s0 * (1.0 + 0.25 * v) * (1.0 + v * (1.0 - 0.5 * shad * s0 * (1.0 + s0))));
                mx1 = max(0.0, mx * (1.0 + 2.0 * v * shad * (1.0 - mx) * u * (1.0 - 0.5 * u)));
            }
            let mn1 = mx1 * (1.0 - s1);
            let sc = (mx1 - mn1) / d;
            r = mn1 + (r - mn) * sc;
            g = mn1 + (g - mn) * sc;
            b = mn1 + (b - mn) * sc;
        }
    }
    if (params.i1 != 0) {
        let lum = 0.288 * r + 0.712 * g;
        let ss = params.fp1;
        r = lum + ss * (r - lum);
        g = lum + ss * (g - lum);
        b = lum + ss * (b - lum);
    }
    let or_ = i32(floor(l2s_lookup(256u, r) * 255.0 + 0.5));
    let og_ = i32(floor(l2s_lookup(256u, g) * 255.0 + 0.5));
    let ob_ = i32(floor(l2s_lookup(256u, b) * 255.0 + 0.5));
    buf_dst[idx] = pack_u8_4(or_, og_, ob_, p.w);
}

// ---------------------------------------------------------------------------
// 3. Photo Filter (Adobe ACE Bradford D50 XYZ_D50 + Optional Integer Color Blend)
// params.i0 = count, params.i1 = preserve
// f0..f8 = mf[0..9], f9..f11 = sc[X,Y,Z], f12..f20 = inv[0..9]
// aux_f32[0..256] = s2l, aux_f32[256..4353] = l2s
// ---------------------------------------------------------------------------
@compute @workgroup_size(256)
fn photo_filter_rgb8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let p = unpack_u8_4(buf_dst[idx]);
    let ir = p.x; let ig = p.y; let ib = p.z;
    let lr = aux_f32[u32(ir)];
    let lg = aux_f32[u32(ig)];
    let lb = aux_f32[u32(ib)];
    let rx = floor((params.fp0 * lr + params.fp1 * lg + params.fp2 * lb) * 32768.0 + 0.5);
    let ry = floor((params.fp3 * lr + params.fp4 * lg + params.fp5 * lb) * 32768.0 + 0.5);
    let rz = floor((params.fp6 * lr + params.fp7 * lg + params.fp8 * lb) * 32768.0 + 0.5);
    let mx = floor(rx * params.fp9 + 0.5) / 32768.0;
    let my = floor(ry * params.fp10 + 0.5) / 32768.0;
    let mz = floor(rz * params.fp11 + 0.5) / 32768.0;
    let or_lin = params.fp12 * mx + params.fp13 * my + params.fp14 * mz;
    let og_lin = params.fp15 * mx + params.fp16 * my + params.fp17 * mz;
    let ob_lin = params.fp18 * mx + params.fp19 * my + params.fp20 * mz;
    var r = clamp(i32(floor(l2s_lookup(256u, or_lin) * 255.0 + 0.5)), 0, 255);
    var g = clamp(i32(floor(l2s_lookup(256u, og_lin) * 255.0 + 0.5)), 0, 255);
    var b = clamp(i32(floor(l2s_lookup(256u, ob_lin) * 255.0 + 0.5)), 0, 255);
    if (params.i1 != 0) {
        let l = working_luma_255(ir, ig, ib);
        let delta = l - working_luma_255(r, g, b);
        r += delta; g += delta; b += delta;
        let mn = min(r, min(g, b));
        let mxv = max(r, max(g, b));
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
        if (mxv > 255) {
            let den = mxv - l;
            if (den > 0) {
                let h = den / 2;
                r = l + ((r - l) * (255 - l) + h) / den;
                g = l + ((g - l) * (255 - l) + h) / den;
                b = l + ((b - l) * (255 - l) + h) / den;
            } else {
                r = l; g = l; b = l;
            }
        }
    }
    buf_dst[idx] = pack_u8_4(r, g, b, p.w);
}

// ---------------------------------------------------------------------------
// 4. Exact Integer Gaussian Blur (Pre-Pad + Odd-Box Schedule + 1D FIR) + USM & High Pass
// ---------------------------------------------------------------------------

// pad_u8_to_i32: i0=w, i1=h, i2=pad, i3=curW, i4=curH, i5=transpose (0 or 1)
@compute @workgroup_size(16, 16)
fn pad_u8_to_i32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i3 || y >= params.i4) { return; }
    let w = params.i0;
    let h = params.i1;
    let pad = params.i2;
    let sx = clamp(x - pad, 0, w - 1);
    let sy = clamp(y - pad, 0, h - 1);
    var src_idx: u32;
    if (params.i5 != 0) {
        // Transpose read: src has original width=h, height=w
        src_idx = u32(sx * h + sy);
    } else {
        src_idx = u32(sy * w + sx);
    }
    store_i32_4_dst(y * params.i3 + x, unpack_u8_4(buf_src[src_idx]));
}

// box_h_i32: i0=srcW, i1=dstW, i2=h, i3=bw, i4=chunkW
// Chunked O(1) sliding-window horizontal box sum (~2.3 reads/px instead of bw reads/px, 0-bit exact).
@compute @workgroup_size(1, 64)
fn box_h_i32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let chunk_x = i32(gid.x);
    let y = i32(gid.y);
    let dst_w = params.i1;
    let chunk_w = params.i4;
    let x0 = chunk_x * chunk_w;
    if (x0 >= dst_w || y >= params.i2) { return; }
    let x1 = min(x0 + chunk_w, dst_w);
    let src_row = y * params.i0;
    let dst_row = y * dst_w;
    let bw = params.i3;
    var acc = vec4<i32>(0);
    for (var k = 0; k < bw; k = k + 1) {
        acc += load_i32_4_src(src_row + x0 + k);
    }
    store_i32_4_dst(dst_row + x0, acc);
    for (var x = x0 + 1; x < x1; x = x + 1) {
        acc = acc - load_i32_4_src(src_row + x - 1) + load_i32_4_src(src_row + x + bw - 1);
        store_i32_4_dst(dst_row + x, acc);
    }
}

// box_v_i32_div: i0=w, i1=srcH, i2=dstH, i3=bw, i4=denom, i5=halfD, i6=chunkH
// Coalesced 64-wide X chunked O(1) sliding-window vertical box sum + exact rounded divide (0-bit exact).
@compute @workgroup_size(64, 1)
fn box_v_i32_div(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let chunk_y = i32(gid.y);
    let w = params.i0;
    let dst_h = params.i2;
    let chunk_h = params.i6;
    let y0 = chunk_y * chunk_h;
    if (x >= w || y0 >= dst_h) { return; }
    let y1 = min(y0 + chunk_h, dst_h);
    let bw = params.i3;
    let denom = vec4<i32>(params.i4);
    let half_d = vec4<i32>(params.i5);
    var acc = vec4<i32>(0);
    for (var k = 0; k < bw; k = k + 1) {
        acc += load_i32_4_src((y0 + k) * w + x);
    }
    store_i32_4_dst(y0 * w + x, (acc + half_d) / denom);
    for (var y = y0 + 1; y < y1; y = y + 1) {
        acc = acc - load_i32_4_src((y - 1) * w + x) + load_i32_4_src((y + bw - 1) * w + x);
        store_i32_4_dst(y * w + x, (acc + half_d) / denom);
    }
}

// fir_h_i32: i0=w, i1=h, i2=rad, i3=sum, i4=halfSum; aux_i32 = full kernel weights
@compute @workgroup_size(16, 16)
fn fir_h_i32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let row = y * params.i0;
    let rad = params.i2;
    var acc = vec4<i32>(0);
    for (var k = -rad; k <= rad; k = k + 1) {
        let sx = clamp(x + k, 0, params.i0 - 1);
        acc += load_i32_4_src(row + sx) * aux_i32[u32(k + rad)];
    }
    store_i32_4_dst(row + x, (acc + vec4<i32>(params.i4)) / vec4<i32>(params.i3));
}

// fir_v_i32: i0=w, i1=h, i2=rad, i3=sum, i4=halfSum; aux_i32 = full kernel weights
@compute @workgroup_size(16, 16)
fn fir_v_i32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let rad = params.i2;
    var acc = vec4<i32>(0);
    for (var k = -rad; k <= rad; k = k + 1) {
        let sy = clamp(y + k, 0, params.i1 - 1);
        acc += load_i32_4_src(sy * params.i0 + x) * aux_i32[u32(k + rad)];
    }
    store_i32_4_dst(y * params.i0 + x, (acc + vec4<i32>(params.i4)) / vec4<i32>(params.i3));
}

// i32_to_u8: i0=w, i1=h, i2=transpose (0 or 1)
@compute @workgroup_size(16, 16)
fn i32_to_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let v = load_i32_4_src(y * params.i0 + x);
    var dst_idx: u32;
    if (params.i2 != 0) {
        dst_idx = u32(x * params.i1 + y);
    } else {
        dst_idx = u32(y * params.i0 + x);
    }
    buf_dst[dst_idx] = pack_u8_4(v.x, v.y, v.z, v.w);
}

// unsharp_combine_u8: buf_dst=orig (rw), buf_src=blurred i32x4; i0=count, i1=threshold, f0=scale
@compute @workgroup_size(256)
fn unsharp_combine_u8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let s = unpack_u8_4(buf_dst[idx]);
    let b = clamp(load_i32_4_src(i32(idx)), vec4<i32>(0), vec4<i32>(255));
    let dr = s.x - b.x; let dg = s.y - b.y; let db = s.z - b.z;
    let thr = params.i1;
    let sc = params.fp0;
    let or_ = select(s.x, i32(floor(f32(s.x) + f32(dr) * sc + 0.5)), abs(dr) >= thr);
    let og_ = select(s.y, i32(floor(f32(s.y) + f32(dg) * sc + 0.5)), abs(dg) >= thr);
    let ob_ = select(s.z, i32(floor(f32(s.z) + f32(db) * sc + 0.5)), abs(db) >= thr);
    buf_dst[idx] = pack_u8_4(or_, og_, ob_, s.w);
}

// highpass_combine_u8: buf_dst=orig (rw), buf_src=blurred i32x4; i0=count
@compute @workgroup_size(256)
fn highpass_combine_u8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let s = unpack_u8_4(buf_dst[idx]);
    let b = clamp(load_i32_4_src(i32(idx)), vec4<i32>(0), vec4<i32>(255));
    buf_dst[idx] = pack_u8_4(128 + s.x - b.x, 128 + s.y - b.y, 128 + s.z - b.z, s.w);
}

// ---------------------------------------------------------------------------
// 5. Motion Blur (1D Horizontal Box + 128-Phase Keys a=-0.75 Vertical Shear)
// ---------------------------------------------------------------------------

// motion_blur_box_h_i32: i0=w, i1=h, i2=left, i3=right, i4=taps, i5=bias, i6=chunkW
// Chunked O(1) sliding-window horizontal motion blur box (0-bit exact).
@compute @workgroup_size(1, 64)
fn motion_blur_box_h_i32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let chunk_x = i32(gid.x);
    let y = i32(gid.y);
    let w = params.i0;
    let chunk_w = params.i6;
    let x0 = chunk_x * chunk_w;
    if (x0 >= w || y >= params.i1) { return; }
    let x1 = min(x0 + chunk_w, w);
    let row = y * w;
    let left = params.i2;
    let right = params.i3;
    let taps = vec4<i32>(params.i4);
    let bias = vec4<i32>(params.i5);
    var acc = vec4<i32>(0);
    for (var k = -left; k <= right; k = k + 1) {
        acc += load_i32_4_src(row + clamp(x0 + k, 0, w - 1));
    }
    store_i32_4_dst(row + x0, (acc + bias) / taps);
    for (var x = x0 + 1; x < x1; x = x + 1) {
        let rem_x = clamp(x - 1 - left, 0, w - 1);
        let add_x = clamp(x + right, 0, w - 1);
        acc = acc - load_i32_4_src(row + rem_x) + load_i32_4_src(row + add_x);
        store_i32_4_dst(row + x, (acc + bias) / taps);
    }
}

fn bicubic_weight_keys(t: f32) -> f32 {
    let a = -0.75;
    let x = abs(t);
    if (x <= 1.0) { return ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0; }
    if (x < 2.0) { return ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a; }
    return 0.0;
}

// motion_blur_v_shear_i32: i0=w, i1=inH, i2=outH, i3=padY, i4=maxVal, f0=sign; aux_f32=shifts
@compute @workgroup_size(16, 16)
fn motion_blur_v_shear_i32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i2) { return; }
    let sh = aux_f32[u32(x)];
    let ys = select(f32(y + params.i3) + sh, f32(y - params.i3) - sh, params.fp0 < 0.0);
    let iy = i32(floor(ys));
    let fy = ys - f32(iy);
    let phase = clamp(i32(floor(fy * 128.0)), 0, 127);
    let t = f32(phase) / 128.0;
    var acc = vec4<f32>(0.0);
    for (var oy = -1; oy <= 2; oy = oy + 1) {
        let wt = bicubic_weight_keys(t - f32(oy));
        let py = clamp(iy + oy, 0, params.i1 - 1);
        acc += vec4<f32>(load_i32_4_src(py * params.i0 + x)) * wt;
    }
    let res = clamp(vec4<i32>(floor(acc + vec4<f32>(0.5))), vec4<i32>(0), vec4<i32>(params.i4));
    store_i32_4_dst(y * params.i0 + x, res);
}

// ---------------------------------------------------------------------------
// 6. Bilateral Surface Blur (RGB8)
// i0=w, i1=h, i2=rad, i3=thresh
// ---------------------------------------------------------------------------
@compute @workgroup_size(16, 16)
fn surface_blur_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let center = unpack_u8_4(buf_src[u32(y * params.i0 + x)]);
    let cr = f32(center.x); let cg = f32(center.y); let cb = f32(center.z);
    let inv_th = 1.0 / (2.5 * f32(max(1, params.i3)));
    let rad = params.i2;
    var sr = 0.0; var sg = 0.0; var sb = 0.0;
    var wr = 0.0; var wg = 0.0; var wb = 0.0;
    for (var dy = -rad; dy <= rad; dy = dy + 1) {
        let ny = clamp(y + dy, 0, params.i1 - 1);
        let row = ny * params.i0;
        for (var dx = -rad; dx <= rad; dx = dx + 1) {
            let nx = clamp(x + dx, 0, params.i0 - 1);
            let sp = unpack_u8_4(buf_src[u32(row + nx)]);
            if (sp.w == 0) { continue; }
            let pr = f32(sp.x); let pg = f32(sp.y); let pb = f32(sp.z);
            let w_r = max(0.0, 1.0 - abs(pr - cr) * inv_th);
            let w_g = max(0.0, 1.0 - abs(pg - cg) * inv_th);
            let w_b = max(0.0, 1.0 - abs(pb - cb) * inv_th);
            sr += pr * w_r; wr += w_r;
            sg += pg * w_g; wg += w_g;
            sb += pb * w_b; wb += w_b;
        }
    }
    let or_ = select(center.x, i32(floor(sr / wr + 0.5)), wr > 0.0);
    let og_ = select(center.y, i32(floor(sg / wg + 0.5)), wg > 0.0);
    let ob_ = select(center.z, i32(floor(sb / wb + 0.5)), wb > 0.0);
    buf_dst[u32(y * params.i0 + x)] = pack_u8_4(or_, og_, ob_, center.w);
}

// ---------------------------------------------------------------------------
// 7. Pixelate: Mosaic (2-pass cell average + fill)
// i0=w, i1=h, i2=cell, i3=cols, i4=rows
// ---------------------------------------------------------------------------
@compute @workgroup_size(16, 16)
fn mosaic_avg_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let cx = i32(gid.x);
    let cy = i32(gid.y);
    if (cx >= params.i3 || cy >= params.i4) { return; }
    let bx = cx * params.i2;
    let by = cy * params.i2;
    let ex = min(params.i0, bx + params.i2);
    let ey = min(params.i1, by + params.i2);
    var acc = vec4<i32>(0);
    var cnt = 0;
    for (var y = by; y < ey; y = y + 1) {
        let row = y * params.i0;
        for (var x = bx; x < ex; x = x + 1) {
            acc += unpack_u8_4(buf_src[u32(row + x)]);
            cnt += 1;
        }
    }
    let c = max(1, cnt);
    let avg = (acc + vec4<i32>(c / 2)) / vec4<i32>(c);
    buf_dst[u32(cy * params.i3 + cx)] = pack_u8_4(avg.x, avg.y, avg.z, avg.w);
}

@compute @workgroup_size(16, 16)
fn mosaic_fill_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let cx = x / params.i2;
    let cy = y / params.i2;
    buf_dst[u32(y * params.i0 + x)] = buf_src[u32(cy * params.i3 + cx)];
}

// ---------------------------------------------------------------------------
// 8. Geometric Distortions (Twirl, Spherize, Pinch — Exact 16.8 Bilinear Sampler)
// ---------------------------------------------------------------------------
fn lerp255(a: i32, b: i32, k: i32) -> i32 {
    return (a * (255 - k) + b * k + 127) / 255;
}

fn sample_distort_u8(w: i32, h: i32, sx_in: f32, sy_in: f32) -> u32 {
    let sx = clamp(sx_in, 0.0, f32(w - 1));
    let sy = clamp(sy_in, 0.0, f32(h - 1));
    let vx = i32(floor(sx * 256.0 + 0.5));
    let vy = i32(floor(sy * 256.0 + 0.5));
    let x0 = clamp(vx >> 8u, 0, w - 1);
    let y0 = clamp(vy >> 8u, 0, h - 1);
    let rx = vx & 255;
    let ry = vy & 255;
    let kx = select(rx - 1, 0, x0 >= w - 1 || rx == 0);
    let ky = select(ry - 1, 0, y0 >= h - 1 || ry == 0);
    let x1 = min(w - 1, x0 + 1);
    let y1 = min(h - 1, y0 + 1);
    let p00 = unpack_u8_4(buf_src[u32(y0 * w + x0)]);
    let p10 = unpack_u8_4(buf_src[u32(y0 * w + x1)]);
    let p01 = unpack_u8_4(buf_src[u32(y1 * w + x0)]);
    let p11 = unpack_u8_4(buf_src[u32(y1 * w + x1)]);
    let t0 = vec4<i32>(
        lerp255(p00.x, p10.x, kx), lerp255(p00.y, p10.y, kx),
        lerp255(p00.z, p10.z, kx), lerp255(p00.w, p10.w, kx),
    );
    let t1 = vec4<i32>(
        lerp255(p01.x, p11.x, kx), lerp255(p01.y, p11.y, kx),
        lerp255(p01.z, p11.z, kx), lerp255(p01.w, p11.w, kx),
    );
    return pack_u8_4(
        lerp255(t0.x, t1.x, ky), lerp255(t0.y, t1.y, ky),
        lerp255(t0.z, t1.z, ky), lerp255(t0.w, t1.w, ky),
    );
}

fn ps_distort_tab14_f32(qi: i32) -> f32 {
    let qf = f32(qi) / 256.0;
    return floor(sqrt(1.0 + qf * qf) * 16384.0 + 0.5) / 16384.0;
}

// twirl_u8: i0=w, i1=h; aux_f32[idx*2] = cos, aux_f32[idx*2+1] = sin
@compute @workgroup_size(16, 16)
fn twirl_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let cx = f32(params.i0) * 0.5;
    let cy = f32(params.i1) * 0.5;
    let dx = f32(x) - cx;
    let dy = f32(y) - cy;
    let big = max(abs(dx), abs(dy));
    let small = min(abs(dx), abs(dy));
    var idx = 0;
    if (big > 0.0) {
        let qi = clamp(i32(floor(small * 256.0 / big)), 0, 256);
        let r = (big * ps_distort_tab14_f32(qi)) / max(1.0, min(cx, cy));
        idx = i32(floor(r * 128.0));
    }
    if (idx <= 0 || idx >= 128) {
        buf_dst[u32(y * params.i0 + x)] = buf_src[u32(y * params.i0 + x)];
        return;
    }
    let c = aux_f32[u32(idx) * 2u];
    let s = aux_f32[u32(idx) * 2u + 1u];
    buf_dst[u32(y * params.i0 + x)] = sample_distort_u8(params.i0, params.i1, cx + dx * c - dy * s, cy + dx * s + dy * c);
}

// spherize_u8: i0=w, i1=h, i2=mode (0=Normal, 1=Horiz, 2=Vert), f0=amount/100
@compute @workgroup_size(16, 16)
fn spherize_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let cx = f32(params.i0) * 0.5;
    let cy = f32(params.i1) * 0.5;
    let rx = max(1.0, cx - 1.0);
    let ry = max(1.0, cy - 1.0);
    let dx = f32(x) - cx;
    let dy = f32(y) - cy;
    let a = params.fp0;
    let two_over_pi = 0.6366197723675814;
    let half_pi = 1.5707963267948966;
    var sx = f32(x);
    var sy = f32(y);
    if (params.i2 == 1) {
        let u = abs(dx) / rx;
        if (u > 0.0 && u < 1.0) {
            let u2 = select(u * (1.0 + a) - a * sin(u * half_pi), u * (1.0 - a) + a * two_over_pi * asin(u), a >= 0.0);
            sx = cx + select(-u2, u2, dx >= 0.0) * rx;
        }
    } else if (params.i2 == 2) {
        let u = abs(dy) / ry;
        if (u > 0.0 && u < 1.0) {
            let u2 = select(u * (1.0 + a) - a * sin(u * half_pi), u * (1.0 - a) + a * two_over_pi * asin(u), a >= 0.0);
            sy = cy + select(-u2, u2, dy >= 0.0) * ry;
        }
    } else {
        let r_px = sqrt(dx * dx + dy * dy);
        let max_bins = i32(floor(min(rx, ry) * 4.0));
        let idx = i32(floor(r_px * 4.0));
        if (max_bins > 0 && idx > 0 && idx < max_bins) {
            let u = f32(idx) / f32(max_bins);
            let u2 = select(u * (1.0 + a) - a * sin(u * half_pi), u * (1.0 - a) + a * two_over_pi * asin(u), a >= 0.0);
            let s = u2 / u;
            sx = cx + dx * s;
            sy = cy + dy * s;
        }
    }
    buf_dst[u32(y * params.i0 + x)] = sample_distort_u8(params.i0, params.i1, sx, sy);
}

// pinch_u8: i0=w, i1=h, f0=amount/128
@compute @workgroup_size(16, 16)
fn pinch_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let cx = f32(params.i0) * 0.5;
    let cy = f32(params.i1) * 0.5;
    let rx = max(1.0, cx);
    let ry = max(1.0, cy);
    let dx = f32(x) - cx;
    let dy = f32(y) - cy;
    let ax = abs(dx) * ry;
    let ay = abs(dy) * rx;
    let big = max(ax, ay);
    let small = min(ax, ay);
    var idx = 0;
    if (big > 0.0) {
        let qi = clamp(i32(floor(small * 256.0 / big)), 0, 256);
        let r = (big * ps_distort_tab14_f32(qi)) / (rx * ry);
        idx = i32(floor(r * 128.0));
    }
    if (idx <= 0 || idx >= 128) {
        buf_dst[u32(y * params.i0 + x)] = buf_src[u32(y * params.i0 + x)];
        return;
    }
    let rq = f32(idx) / 128.0;
    let u = 1.0 - rq * rq;
    let s = 1.0 + params.fp0 * u * u;
    buf_dst[u32(y * params.i0 + x)] = sample_distort_u8(params.i0, params.i1, cx + dx * s, cy + dy * s);
}

// ===========================================================================
// 9. Compact 4 B/px (u32) + Packed 8 B/px (u16x2) Gaussian & Motion Blur
// Cuts VRAM footprint and memory bandwidth by 2.7x-4x on Windows DX12 / Linux Vulkan!
// ===========================================================================

fn load_u16_4_src(pixel_idx: i32) -> vec4<u32> {
    let base = u32(pixel_idx) * 2u;
    let lo = buf_src[base];
    let hi = buf_src[base + 1u];
    return vec4<u32>(lo & 65535u, lo >> 16u, hi & 65535u, hi >> 16u);
}

fn store_u16_4_dst(pixel_idx: i32, v: vec4<u32>) {
    let base = u32(pixel_idx) * 2u;
    buf_dst[base] = (v.x & 65535u) | ((v.y & 65535u) << 16u);
    buf_dst[base + 1u] = (v.z & 65535u) | ((v.w & 65535u) << 16u);
}

fn unpack_u8_4u(px: u32) -> vec4<u32> {
    return vec4<u32>(
        px & 255u,
        (px >> 8u) & 255u,
        (px >> 16u) & 255u,
        (px >> 24u) & 255u,
    );
}

fn pack_u8_4u(v: vec4<u32>) -> u32 {
    return (min(v.x, 255u))
        | (min(v.y, 255u) << 8u)
        | (min(v.z, 255u) << 16u)
        | (min(v.w, 255u) << 24u);
}

// pad_u8_to_u8: i0=w, i1=h, i2=pad, i3=curW, i4=curH, i5=transpose (0 or 1)
@compute @workgroup_size(16, 16)
fn pad_u8_to_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i3 || y >= params.i4) { return; }
    let w = params.i0;
    let h = params.i1;
    let pad = params.i2;
    let sx = clamp(x - pad, 0, w - 1);
    let sy = clamp(y - pad, 0, h - 1);
    var src_idx: u32;
    if (params.i5 != 0) {
        src_idx = u32(sx * h + sy);
    } else {
        src_idx = u32(sy * w + sx);
    }
    buf_dst[u32(y * params.i3 + x)] = buf_src[src_idx];
}

// transpose_u8_out: i0=w, i1=h (writes src[y*w+x] -> dst[x*h+y])
@compute @workgroup_size(16, 16)
fn transpose_u8_out(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    buf_dst[u32(x * params.i1 + y)] = buf_src[u32(y * params.i0 + x)];
}

// box_h_u8_to_u16: i0=srcW, i1=dstW, i2=h, i3=bw, i4=chunkW (exact for bw <= 255)
@compute @workgroup_size(1, 64)
fn box_h_u8_to_u16(@builtin(global_invocation_id) gid: vec3<u32>) {
    let chunk_x = i32(gid.x);
    let y = i32(gid.y);
    let dst_w = params.i1;
    let chunk_w = params.i4;
    let x0 = chunk_x * chunk_w;
    if (x0 >= dst_w || y >= params.i2) { return; }
    let x1 = min(x0 + chunk_w, dst_w);
    let src_row = y * params.i0;
    let dst_row = y * dst_w;
    let bw = params.i3;
    var acc = vec4<u32>(0u);
    for (var k = 0; k < bw; k = k + 1) {
        acc += unpack_u8_4u(buf_src[u32(src_row + x0 + k)]);
    }
    store_u16_4_dst(dst_row + x0, acc);
    for (var x = x0 + 1; x < x1; x = x + 1) {
        acc = acc - unpack_u8_4u(buf_src[u32(src_row + x - 1)])
                  + unpack_u8_4u(buf_src[u32(src_row + x + bw - 1)]);
        store_u16_4_dst(dst_row + x, acc);
    }
}

// box_v_u16_div_to_u8: i0=w, i1=srcH, i2=dstH, i3=bw, i4=denom, i5=halfD, i6=chunkH
@compute @workgroup_size(64, 1)
fn box_v_u16_div_to_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let chunk_y = i32(gid.y);
    let w = params.i0;
    let dst_h = params.i2;
    let chunk_h = params.i6;
    let y0 = chunk_y * chunk_h;
    if (x >= w || y0 >= dst_h) { return; }
    let y1 = min(y0 + chunk_h, dst_h);
    let bw = params.i3;
    let denom = vec4<u32>(u32(params.i4));
    let half_d = vec4<u32>(u32(params.i5));
    var acc = vec4<u32>(0u);
    for (var k = 0; k < bw; k = k + 1) {
        acc += load_u16_4_src((y0 + k) * w + x);
    }
    buf_dst[u32(y0 * w + x)] = pack_u8_4u((acc + half_d) / denom);
    for (var y = y0 + 1; y < y1; y = y + 1) {
        acc = acc - load_u16_4_src((y - 1) * w + x)
                  + load_u16_4_src((y + bw - 1) * w + x);
        buf_dst[u32(y * w + x)] = pack_u8_4u((acc + half_d) / denom);
    }
}

// fir_h_u8: i0=w, i1=h, i2=rad, i3=sum, i4=halfSum; aux_i32 = full kernel weights (u32 -> u32)
@compute @workgroup_size(16, 16)
fn fir_h_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let row = y * params.i0;
    let rad = params.i2;
    var acc = vec4<i32>(0);
    for (var k = -rad; k <= rad; k = k + 1) {
        let sx = clamp(x + k, 0, params.i0 - 1);
        acc += unpack_u8_4(buf_src[u32(row + sx)]) * aux_i32[u32(k + rad)];
    }
    let v = (acc + vec4<i32>(params.i4)) / vec4<i32>(params.i3);
    buf_dst[u32(row + x)] = pack_u8_4(v.x, v.y, v.z, v.w);
}

// fir_v_u8: i0=w, i1=h, i2=rad, i3=sum, i4=halfSum; aux_i32 = full kernel weights (u32 -> u32)
@compute @workgroup_size(16, 16)
fn fir_v_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let rad = params.i2;
    var acc = vec4<i32>(0);
    for (var k = -rad; k <= rad; k = k + 1) {
        let sy = clamp(y + k, 0, params.i1 - 1);
        acc += unpack_u8_4(buf_src[u32(sy * params.i0 + x)]) * aux_i32[u32(k + rad)];
    }
    let v = (acc + vec4<i32>(params.i4)) / vec4<i32>(params.i3);
    buf_dst[u32(y * params.i0 + x)] = pack_u8_4(v.x, v.y, v.z, v.w);
}

// unsharp_combine_u8_compact: buf_dst=orig (u32 rw), buf_src=blurred (u32 ro); i0=count, i1=threshold, fp0=scale
@compute @workgroup_size(256)
fn unsharp_combine_u8_compact(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let s = unpack_u8_4(buf_dst[idx]);
    let b = unpack_u8_4(buf_src[idx]);
    let dr = s.x - b.x; let dg = s.y - b.y; let db = s.z - b.z;
    let thr = params.i1;
    let sc = params.fp0;
    let or_ = select(s.x, i32(floor(f32(s.x) + f32(dr) * sc + 0.5)), abs(dr) >= thr);
    let og_ = select(s.y, i32(floor(f32(s.y) + f32(dg) * sc + 0.5)), abs(dg) >= thr);
    let ob_ = select(s.z, i32(floor(f32(s.z) + f32(db) * sc + 0.5)), abs(db) >= thr);
    buf_dst[idx] = pack_u8_4(or_, og_, ob_, s.w);
}

// highpass_combine_u8_compact: buf_dst=orig (u32 rw), buf_src=blurred (u32 ro); i0=count
@compute @workgroup_size(256)
fn highpass_combine_u8_compact(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let s = unpack_u8_4(buf_dst[idx]);
    let b = unpack_u8_4(buf_src[idx]);
    buf_dst[idx] = pack_u8_4(128 + s.x - b.x, 128 + s.y - b.y, 128 + s.z - b.z, s.w);
}

// motion_blur_box_h_u8: i0=w, i1=h, i2=left, i3=right, i4=taps, i5=bias, i6=chunkW (u32 -> u32)
@compute @workgroup_size(1, 64)
fn motion_blur_box_h_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let chunk_x = i32(gid.x);
    let y = i32(gid.y);
    let w = params.i0;
    let chunk_w = params.i6;
    let x0 = chunk_x * chunk_w;
    if (x0 >= w || y >= params.i1) { return; }
    let x1 = min(x0 + chunk_w, w);
    let row = y * w;
    let left = params.i2;
    let right = params.i3;
    let taps = vec4<i32>(params.i4);
    let bias = vec4<i32>(params.i5);
    var acc = vec4<i32>(0);
    for (var k = -left; k <= right; k = k + 1) {
        acc += unpack_u8_4(buf_src[u32(row + clamp(x0 + k, 0, w - 1))]);
    }
    let q0 = (acc + bias) / taps;
    buf_dst[u32(row + x0)] = pack_u8_4(q0.x, q0.y, q0.z, q0.w);
    for (var x = x0 + 1; x < x1; x = x + 1) {
        let rem_x = clamp(x - 1 - left, 0, w - 1);
        let add_x = clamp(x + right, 0, w - 1);
        acc = acc - unpack_u8_4(buf_src[u32(row + rem_x)])
                  + unpack_u8_4(buf_src[u32(row + add_x)]);
        let q = (acc + bias) / taps;
        buf_dst[u32(row + x)] = pack_u8_4(q.x, q.y, q.z, q.w);
    }
}

// motion_blur_v_shear_u8: i0=w, i1=inH, i2=outH, i3=padY, i4=maxVal, fp0=sign; aux_f32=shifts (u32 -> u32)
@compute @workgroup_size(16, 16)
fn motion_blur_v_shear_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i2) { return; }
    let sh = aux_f32[u32(x)];
    let ys = select(f32(y + params.i3) + sh, f32(y - params.i3) - sh, params.fp0 < 0.0);
    let iy = i32(floor(ys));
    let fy = ys - f32(iy);
    let phase = clamp(i32(floor(fy * 128.0)), 0, 127);
    let t = f32(phase) / 128.0;
    var acc = vec4<f32>(0.0);
    for (var oy = -1; oy <= 2; oy = oy + 1) {
        let wt = bicubic_weight_keys(t - f32(oy));
        let py = clamp(iy + oy, 0, params.i1 - 1);
        acc += vec4<f32>(unpack_u8_4(buf_src[u32(py * params.i0 + x)])) * wt;
    }
    let res = clamp(vec4<i32>(floor(acc + vec4<f32>(0.5))), vec4<i32>(0), vec4<i32>(params.i4));
    buf_dst[u32(y * params.i0 + x)] = pack_u8_4(res.x, res.y, res.z, res.w);
}

// ===========================================================================
// 10. Workgroup-SRAM O(1) Perreault-Hebert Median (16 KB universal baseline, 0-bit exact)
// ===========================================================================

fn find_bin16_u32(v0: vec4<u32>, v1: vec4<u32>, v2: vec4<u32>, v3: vec4<u32>, tgt: u32) -> vec2<u32> {
    var a = 0u;
    var n = a + v0.x; if (n > tgt) { return vec2<u32>(0u, a); } a = n;
    n = a + v0.y; if (n > tgt) { return vec2<u32>(1u, a); } a = n;
    n = a + v0.z; if (n > tgt) { return vec2<u32>(2u, a); } a = n;
    n = a + v0.w; if (n > tgt) { return vec2<u32>(3u, a); } a = n;
    n = a + v1.x; if (n > tgt) { return vec2<u32>(4u, a); } a = n;
    n = a + v1.y; if (n > tgt) { return vec2<u32>(5u, a); } a = n;
    n = a + v1.z; if (n > tgt) { return vec2<u32>(6u, a); } a = n;
    n = a + v1.w; if (n > tgt) { return vec2<u32>(7u, a); } a = n;
    n = a + v2.x; if (n > tgt) { return vec2<u32>(8u, a); } a = n;
    n = a + v2.y; if (n > tgt) { return vec2<u32>(9u, a); } a = n;
    n = a + v2.z; if (n > tgt) { return vec2<u32>(10u, a); } a = n;
    n = a + v2.w; if (n > tgt) { return vec2<u32>(11u, a); } a = n;
    n = a + v3.x; if (n > tgt) { return vec2<u32>(12u, a); } a = n;
    n = a + v3.y; if (n > tgt) { return vec2<u32>(13u, a); } a = n;
    n = a + v3.z; if (n > tgt) { return vec2<u32>(14u, a); } a = n;
    return vec2<u32>(15u, a);
}

var<workgroup> col_coarse_16k: array<u32, 224>;  // 56 cols * 4 u32 = 896 B
var<workgroup> col_fine_16k: array<u32, 3584>;   // 16 * 56 cols * 4 u32 = 14,336 B (Total 15,232 B < 16 KB)

// median_sram_u8_16k: i0=w, i1=h, i2=r, i3=wStrip, i4=tileH, i5=midRank, i6=yStart, i7=yEnd
@compute @workgroup_size(64)
fn median_sram_u8_16k(
    @builtin(workgroup_id) wgid: vec3<u32>,
    @builtin(local_invocation_index) tid_u: u32,
) {
    let tid = i32(tid_u);
    let w = params.i0;
    let h = params.i1;
    let r = params.i2;
    let w_strip = params.i3;
    let tile_h = params.i4;
    let mid_rank = u32(params.i5);
    let y_start = params.i6;
    let y_end = params.i7;

    let col_w = w_strip + 2 * r;
    let win_w = 2 * r + 1;
    let x0 = i32(wgid.x) * w_strip;
    let y0 = y_start + i32(wgid.y) * tile_h;
    let y1 = min(y_end, y0 + tile_h);
    let valid_tile = (x0 < w) && (y0 < y_end);

    let sx = clamp(x0 - r + tid, 0, w - 1);
    let out_x = x0 + tid;
    let active_col = valid_tile && (tid < col_w);
    let active_out = valid_tile && (tid < w_strip) && (out_x < w);

    for (var ch = 0u; ch < 3u; ch = ch + 1u) {
        let ch_shift = ch * 8u;
        if (active_col) {
            let c_base = u32(tid) * 4u;
            col_coarse_16k[c_base] = 0u;
            col_coarse_16k[c_base + 1u] = 0u;
            col_coarse_16k[c_base + 2u] = 0u;
            col_coarse_16k[c_base + 3u] = 0u;
            for (var b = 0u; b < 16u; b = b + 1u) {
                let f_base = (b * u32(col_w) + u32(tid)) * 4u;
                col_fine_16k[f_base] = 0u;
                col_fine_16k[f_base + 1u] = 0u;
                col_fine_16k[f_base + 2u] = 0u;
                col_fine_16k[f_base + 3u] = 0u;
            }
        }
        workgroupBarrier();

        if (active_col) {
            let c_base = u32(tid) * 4u;
            for (var dy = -r; dy <= r; dy = dy + 1) {
                let sy = clamp(y0 + dy, 0, h - 1);
                let v = (buf_src[u32(sy * w + sx)] >> ch_shift) & 255u;
                let b = v >> 4u;
                let lo = v & 15u;
                col_coarse_16k[c_base + (b >> 2u)] += 1u << ((b & 3u) * 8u);
                let f_base = (b * u32(col_w) + u32(tid)) * 4u;
                col_fine_16k[f_base + (lo >> 2u)] += 1u << ((lo & 3u) * 8u);
            }
        }
        workgroupBarrier();

        for (var y = y0; y < y1; y = y + 1) {
            if (y > y0 && active_col) {
                let out_y = clamp(y - 1 - r, 0, h - 1);
                let in_y = clamp(y + r, 0, h - 1);
                if (out_y != in_y) {
                    let ov = (buf_src[u32(out_y * w + sx)] >> ch_shift) & 255u;
                    let iv = (buf_src[u32(in_y * w + sx)] >> ch_shift) & 255u;
                    if (ov != iv) {
                        let c_base = u32(tid) * 4u;
                        let ob = ov >> 4u;
                        let olo = ov & 15u;
                        let ib = iv >> 4u;
                        let ilo = iv & 15u;
                        col_coarse_16k[c_base + (ob >> 2u)] -= 1u << ((ob & 3u) * 8u);
                        let of_base = (ob * u32(col_w) + u32(tid)) * 4u;
                        col_fine_16k[of_base + (olo >> 2u)] -= 1u << ((olo & 3u) * 8u);
                        col_coarse_16k[c_base + (ib >> 2u)] += 1u << ((ib & 3u) * 8u);
                        let if_base = (ib * u32(col_w) + u32(tid)) * 4u;
                        col_fine_16k[if_base + (ilo >> 2u)] += 1u << ((ilo & 3u) * 8u);
                    }
                }
            }
            workgroupBarrier();

            if (active_out) {
                var c0 = vec4<u32>(0u); var c1 = vec4<u32>(0u);
                var c2 = vec4<u32>(0u); var c3 = vec4<u32>(0u);
                var base_c = u32(tid) * 4u;
                for (var k = 0; k < win_w; k = k + 1) {
                    c0 += unpack_u8_4u(col_coarse_16k[base_c]);
                    c1 += unpack_u8_4u(col_coarse_16k[base_c + 1u]);
                    c2 += unpack_u8_4u(col_coarse_16k[base_c + 2u]);
                    c3 += unpack_u8_4u(col_coarse_16k[base_c + 3u]);
                    base_c += 4u;
                }
                let ba = find_bin16_u32(c0, c1, c2, c3, mid_rank);
                let bucket = ba.x;
                let rem = mid_rank - ba.y;

                var f0 = vec4<u32>(0u); var f1 = vec4<u32>(0u);
                var f2 = vec4<u32>(0u); var f3 = vec4<u32>(0u);
                var base_f = (bucket * u32(col_w) + u32(tid)) * 4u;
                for (var k = 0; k < win_w; k = k + 1) {
                    f0 += unpack_u8_4u(col_fine_16k[base_f]);
                    f1 += unpack_u8_4u(col_fine_16k[base_f + 1u]);
                    f2 += unpack_u8_4u(col_fine_16k[base_f + 2u]);
                    f3 += unpack_u8_4u(col_fine_16k[base_f + 3u]);
                    base_f += 4u;
                }
                let off = find_bin16_u32(f0, f1, f2, f3, rem).x;
                let med = (bucket << 4u) | off;
                let dst_idx = u32(y * w + out_x);
                if (ch == 0u) {
                    buf_dst[dst_idx] = (buf_src[dst_idx] & 0xFF000000u) | med;
                } else {
                    buf_dst[dst_idx] = buf_dst[dst_idx] | (med << ch_shift);
                }
            }
            workgroupBarrier();
        }
    }
}

// ===========================================================================
// 11. Exact 1530-Step Integer Master Hue/Saturation, 3x3 Sharpen, Invert, Desaturate
// ===========================================================================

// hue_sat_master_rgb8: i0=count, i1=hShiftMod, i2=sat, i3=sBytePos, i4=sByteNeg, i5=light, i6=lScale
@compute @workgroup_size(256)
fn hue_sat_master_rgb8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let s0 = unpack_u8_4(buf_dst[idx]);
    var r = s0.x; var g = s0.y; var b = s0.z;
    if (params.i5 < 0) {
        r = (r * params.i6 + 127) / 255;
        g = (g * params.i6 + 127) / 255;
        b = (b * params.i6 + 127) / 255;
    } else if (params.i5 > 0) {
        r += ((255 - r) * params.i6 + 127) / 255;
        g += ((255 - g) * params.i6 + 127) / 255;
        b += ((255 - b) * params.i6 + 127) / 255;
    }
    var mx = max(r, max(g, b));
    var mn = min(r, min(g, b));
    let d0 = mx - mn;
    if (d0 == 0) {
        buf_dst[idx] = pack_u8_4(mx, mx, mx, s0.w);
        return;
    }
    let half_d = d0 >> 1u;
    var sec: i32;
    var f: i32;
    if (mx == r) {
        if (g >= b) { sec = 0; f = ((g - b) * 255 + half_d) / d0; }
        else        { sec = 5; f = 255 - (((b - g) * 255 + half_d) / d0); }
    } else if (mx == g) {
        if (b >= r) { sec = 2; f = ((b - r) * 255 + half_d) / d0; }
        else        { sec = 1; f = 255 - (((r - b) * 255 + half_d) / d0); }
    } else {
        if (r >= g) { sec = 4; f = ((r - g) * 255 + half_d) / d0; }
        else        { sec = 3; f = 255 - (((g - r) * 255 + half_d) / d0); }
    }
    var h_idx = sec * 255 + f + params.i1;
    if (h_idx >= 1530) { h_idx -= 1530; }
    let s = mx + mn;
    var d = d0;
    let max_d = min(s, 510 - s);
    if (params.i2 > 0 && max_d > 0) {
        let den = max(1, 255 - params.i3);
        d = min(max_d, (d * 255 + (den - 1) / 2) / den);
    } else if (params.i2 < 0) {
        d = (d * (255 - params.i4) + 127) / 255;
    }
    mx = (s + d) >> 1u;
    mn = (s - d) >> 1u;
    d = mx - mn;
    let sec2 = h_idx / 255;
    let rem = h_idx - sec2 * 255;
    let up = mn + ((d * rem + 127) >> 8u);
    let dn = mn + ((d * (255 - rem) + 127) >> 8u);
    var or_: i32; var og_: i32; var ob_: i32;
    switch (sec2) {
        case 0: { or_ = mx; og_ = up; ob_ = mn; }
        case 1: { or_ = dn; og_ = mx; ob_ = mn; }
        case 2: { or_ = mn; og_ = mx; ob_ = up; }
        case 3: { or_ = mn; og_ = dn; ob_ = mx; }
        case 4: { or_ = up; og_ = mn; ob_ = mx; }
        default: { or_ = mx; og_ = mn; ob_ = dn; }
    }
    buf_dst[idx] = pack_u8_4(or_, og_, ob_, s0.w);
}

// convolve3x3_cross_u8: i0=w, i1=h, i2=center, i3=ortho, i4=diag, i5=shift, i6=bias
@compute @workgroup_size(16, 16)
fn convolve3x3_cross_u8(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    if (x >= params.i0 || y >= params.i1) { return; }
    let w = params.i0;
    let h = params.i1;
    let xm = max(0, x - 1); let xp = min(w - 1, x + 1);
    let ym = max(0, y - 1); let yp = min(h - 1, y + 1);
    let c = unpack_u8_4(buf_src[u32(y * w + x)]);
    var acc = c * params.i2
        + (unpack_u8_4(buf_src[u32(ym * w + x)]) + unpack_u8_4(buf_src[u32(yp * w + x)])
         + unpack_u8_4(buf_src[u32(y * w + xm)]) + unpack_u8_4(buf_src[u32(y * w + xp)])) * params.i3;
    if (params.i4 != 0) {
        acc += (unpack_u8_4(buf_src[u32(ym * w + xm)]) + unpack_u8_4(buf_src[u32(ym * w + xp)])
              + unpack_u8_4(buf_src[u32(yp * w + xm)]) + unpack_u8_4(buf_src[u32(yp * w + xp)])) * params.i4;
    }
    let sh = u32(params.i5);
    let out_v = (acc + vec4<i32>(params.i6)) >> vec4<u32>(sh);
    buf_dst[u32(y * w + x)] = pack_u8_4(out_v.x, out_v.y, out_v.z, c.w);
}

// invert_rgb8: i0=count (in-place on buf_dst)
@compute @workgroup_size(256)
fn invert_rgb8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let p = unpack_u8_4(buf_dst[idx]);
    buf_dst[idx] = pack_u8_4(255 - p.x, 255 - p.y, 255 - p.z, p.w);
}

// desaturate_rgb8: i0=count (in-place on buf_dst)
@compute @workgroup_size(256)
fn desaturate_rgb8(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(num_workgroups) num_wg: vec3<u32>,
) {
    let idx = linear_idx_1d(gid, num_wg);
    if (idx >= u32(params.i0)) { return; }
    let p = unpack_u8_4(buf_dst[idx]);
    let mx = max(p.x, max(p.y, p.z));
    let mn = min(p.x, min(p.y, p.z));
    let v = (mx + mn) >> 1u;
    buf_dst[idx] = pack_u8_4(v, v, v, p.w);
}

// ===========================================================================
// 12. Linear 32-bit Float RAW Pipeline (RCD Demosaic + A-Trous Denoise + 2x Super Resolution)
// ===========================================================================

fn bayer_color(x: i32, y: i32, pat: i32) -> i32 {
    let rx = x & 1;
    let ry = y & 1;
    if (pat == 0) { return select(select(1, 2, ry == 1 && rx == 1), 0, ry == 0 && rx == 0); }
    if (pat == 1) { return select(select(1, 0, ry == 1 && rx == 1), 2, ry == 0 && rx == 0); }
    if (pat == 2) { return select(select(1, 2, ry == 1 && rx == 0), 0, ry == 0 && rx == 1); }
    return select(select(1, 0, ry == 1 && rx == 0), 2, ry == 0 && rx == 1);
}

fn sample_cfa_clamped(w: i32, h: i32, x: i32, y: i32) -> f32 {
    let cx = clamp(x, 0, w - 1);
    let cy = clamp(y, 0, h - 1);
    return aux_f32[u32(cy * w + cx)];
}

fn sample_green_clamped(w: i32, h: i32, x: i32, y: i32) -> f32 {
    let cx = clamp(x, 0, w - 1);
    let cy = clamp(y, 0, h - 1);
    return bitcast<f32>(buf_src[u32(cy * w + cx)]);
}

fn load_f32_4_src(pixel_idx: i32) -> vec4<f32> {
    let base = u32(pixel_idx) * 4u;
    return vec4<f32>(
        bitcast<f32>(buf_src[base]),
        bitcast<f32>(buf_src[base + 1u]),
        bitcast<f32>(buf_src[base + 2u]),
        bitcast<f32>(buf_src[base + 3u]),
    );
}

fn store_f32_4_dst(pixel_idx: i32, v: vec4<f32>) {
    let base = u32(pixel_idx) * 4u;
    buf_dst[base] = bitcast<u32>(v.x);
    buf_dst[base + 1u] = bitcast<u32>(v.y);
    buf_dst[base + 2u] = bitcast<u32>(v.z);
    buf_dst[base + 3u] = bitcast<u32>(v.w);
}

// raw_rcd_green_f32: aux_f32=cfa, buf_dst=green(f32 bits); i0=w, i1=h, i2=cfa_pat
@compute @workgroup_size(16, 16)
fn raw_rcd_green_f32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    let w = params.i0;
    let h = params.i1;
    if (x >= w || y >= h) { return; }
    let idx = u32(y * w + x);
    if (bayer_color(x, y, params.i2) == 1) {
        buf_dst[idx] = bitcast<u32>(aux_f32[idx]);
        return;
    }
    let eps = 1e-5;
    let c0 = sample_cfa_clamped(w, h, x, y);
    let gn = sample_cfa_clamped(w, h, x, y - 1);
    let gs = sample_cfa_clamped(w, h, x, y + 1);
    let gw = sample_cfa_clamped(w, h, x - 1, y);
    let ge = sample_cfa_clamped(w, h, x + 1, y);
    let cn = sample_cfa_clamped(w, h, x, y - 2);
    let cs = sample_cfa_clamped(w, h, x, y + 2);
    let cw = sample_cfa_clamped(w, h, x - 2, y);
    let ce = sample_cfa_clamped(w, h, x + 2, y);

    let v_grad = abs(gn - gs) + abs(2.0 * c0 - cn - cs)
        + 0.5 * (abs(sample_cfa_clamped(w, h, x, y - 3) - gn)
               + abs(sample_cfa_clamped(w, h, x, y + 3) - gs));
    let h_grad = abs(gw - ge) + abs(2.0 * c0 - cw - ce)
        + 0.5 * (abs(sample_cfa_clamped(w, h, x - 3, y) - gw)
               + abs(sample_cfa_clamped(w, h, x + 3, y) - ge));

    let v_est = 0.5 * (gn + gs) + 0.25 * (2.0 * c0 - cn - cs);
    let h_est = 0.5 * (gw + ge) + 0.25 * (2.0 * c0 - cw - ce);
    let wv = 1.0 / (v_grad * v_grad + eps);
    let wh = 1.0 / (h_grad * h_grad + eps);
    let est = (wv * v_est + wh * h_est) / (wv + wh);
    let g_min = min(min(gn, gs), min(gw, ge));
    let g_max = max(max(gn, gs), max(gw, ge));
    buf_dst[idx] = bitcast<u32>(max(clamp(est, g_min * 0.85, g_max * 1.15), 0.0));
}

// raw_rcd_chroma_f32: aux_f32=cfa, buf_src=green(f32 bits), aux_i32=clipped_bitset, buf_dst=rgba32f
@compute @workgroup_size(16, 16)
fn raw_rcd_chroma_f32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    let w = params.i0;
    let h = params.i1;
    if (x >= w || y >= h) { return; }
    let idx = y * w + x;
    let ch = bayer_color(x, y, params.i2);
    let g0 = bitcast<f32>(buf_src[u32(idx)]);
    let eps = 1e-5;

    var r = g0;
    var g = g0;
    var b = g0;
    if (ch == 0 || ch == 2) {
        let d_nw = sample_cfa_clamped(w, h, x - 1, y - 1) - sample_green_clamped(w, h, x - 1, y - 1);
        let d_ne = sample_cfa_clamped(w, h, x + 1, y - 1) - sample_green_clamped(w, h, x + 1, y - 1);
        let d_sw = sample_cfa_clamped(w, h, x - 1, y + 1) - sample_green_clamped(w, h, x - 1, y + 1);
        let d_se = sample_cfa_clamped(w, h, x + 1, y + 1) - sample_green_clamped(w, h, x + 1, y + 1);
        let dp = d_nw - d_se;
        let dq = d_ne - d_sw;
        let wp = 1.0 / (dp * dp + eps);
        let wq = 1.0 / (dq * dq + eps);
        let opp_diff = (wp * 0.5 * (d_nw + d_se) + wq * 0.5 * (d_ne + d_sw)) / (wp + wq);
        if (ch == 0) {
            r = aux_f32[u32(idx)];
            b = max(g0 + opp_diff, 0.0);
        } else {
            b = aux_f32[u32(idx)];
            r = max(g0 + opp_diff, 0.0);
        }
    } else {
        let dh_l = sample_cfa_clamped(w, h, x - 1, y) - sample_green_clamped(w, h, x - 1, y);
        let dh_r = sample_cfa_clamped(w, h, x + 1, y) - sample_green_clamped(w, h, x + 1, y);
        let dv_u = sample_cfa_clamped(w, h, x, y - 1) - sample_green_clamped(w, h, x, y - 1);
        let dv_d = sample_cfa_clamped(w, h, x, y + 1) - sample_green_clamped(w, h, x, y + 1);
        let h_val = max(g0 + 0.5 * (dh_l + dh_r), 0.0);
        let v_val = max(g0 + 0.5 * (dv_u + dv_d), 0.0);
        let horiz_ch = bayer_color(min(x + 1, w - 1), y, params.i2);
        if (horiz_ch == 0) {
            r = h_val; b = v_val;
        } else {
            b = h_val; r = v_val;
        }
    }

    let clip_word = bitcast<u32>(aux_i32[u32(idx) >> 5u]);
    if (((clip_word >> (u32(idx) & 31u)) & 1u) != 0u) {
        let max_c = max(r, max(g, b));
        let min_c = min(r, min(g, b));
        if (max_c > 0.98) {
            let blend = clamp((max_c - 0.98) / 0.35, 0.0, 1.0);
            let lum = max(r * 0.2126 + g * 0.7152 + b * 0.0722, min_c);
            let tgt_v = max(lum, max_c * 0.96);
            r = r * (1.0 - blend) + tgt_v * blend;
            g = g * (1.0 - blend) + tgt_v * blend;
            b = b * (1.0 - blend) + tgt_v * blend;
        }
    }
    store_f32_4_dst(idx, vec4<f32>(r, g, b, 1.0));
}

fn lin_rgb_to_ycbcr(c: vec3<f32>) -> vec3<f32> {
    let y = 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
    return vec3<f32>(y, (c.z - y) * 0.5389, (c.x - y) * 0.6350);
}

fn ycbcr_to_lin_rgb(ycc: vec3<f32>) -> vec3<f32> {
    let r = ycc.x + ycc.z / 0.6350;
    let b = ycc.x + ycc.y / 0.5389;
    let g = (ycc.x - 0.2126 * r - 0.0722 * b) / 0.7152;
    return max(vec3<f32>(r, g, b), vec3<f32>(0.0));
}

// raw_enhance_denoise_step_f32: buf_src=rgba32f, buf_dst=rgba32f
// i0=w, i1=h, i2=step, i3=do_luma, i4=do_chroma, fp0=inv_2sy2, fp1=inv_2sc2
@compute @workgroup_size(16, 16)
fn raw_enhance_denoise_step_f32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = i32(gid.x);
    let y = i32(gid.y);
    let w = params.i0;
    let h = params.i1;
    if (x >= w || y >= h) { return; }
    let idx = y * w + x;
    let c_rgba = load_f32_4_src(idx);
    let c_ycc = lin_rgb_to_ycbcr(c_rgba.xyz);

    var kw = array<f32, 3>(0.25, 0.5, 0.25);
    var acc_y = 0.0; var w_y = 0.0;
    var acc_cb = 0.0; var acc_cr = 0.0; var w_c = 0.0;
    let adaptive = 1.0 + sqrt(max(c_ycc.x, 0.0)) * 2.0;

    for (var ky = 0; ky < 3; ky = ky + 1) {
        let ny = clamp(y + (ky - 1) * params.i2, 0, h - 1);
        for (var kx = 0; kx < 3; kx = kx + 1) {
            let nx = clamp(x + (kx - 1) * params.i2, 0, w - 1);
            let sp = kw[kx] * kw[ky];
            let n_ycc = lin_rgb_to_ycbcr(load_f32_4_src(ny * w + nx).xyz);
            let dy = n_ycc.x - c_ycc.x;
            if (params.i3 != 0) {
                let wr = sp * exp(-(dy * dy) * params.fp0 / adaptive);
                acc_y += n_ycc.x * wr;
                w_y += wr;
            }
            if (params.i4 != 0) {
                let dcb = n_ycc.y - c_ycc.y;
                let dcr = n_ycc.z - c_ycc.z;
                let dc2 = dcb * dcb + dcr * dcr + dy * dy * 0.35;
                let wc = sp * exp(-dc2 * params.fp1);
                acc_cb += n_ycc.y * wc;
                acc_cr += n_ycc.z * wc;
                w_c += wc;
            }
        }
    }
    let out_y = select(c_ycc.x, acc_y / w_y, params.i3 != 0 && w_y > 1e-6);
    let out_cb = select(c_ycc.y, acc_cb / w_c, params.i4 != 0 && w_c > 1e-6);
    let out_cr = select(c_ycc.z, acc_cr / w_c, params.i4 != 0 && w_c > 1e-6);
    let out_rgb = ycbcr_to_lin_rgb(vec3<f32>(out_y, out_cb, out_cr));
    store_f32_4_dst(idx, vec4<f32>(out_rgb, c_rgba.w));
}

fn sample_f4_clamped(w: i32, h: i32, x: i32, y: i32) -> vec4<f32> {
    let cx = clamp(x, 0, w - 1);
    let cy = clamp(y, 0, h - 1);
    return load_f32_4_src(cy * w + cx);
}

fn catmull4(t: f32, p0: vec4<f32>, p1: vec4<f32>, p2: vec4<f32>, p3: vec4<f32>) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * ((2.0 * p1) + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
}

// raw_enhance_superres_2x_f32: buf_src=rgba32f (sw x sh), buf_dst=rgba32f (dw x dh)
// i0=sw, i1=sh, i2=dw, i3=dh, fp0=boost
@compute @workgroup_size(16, 16)
fn raw_enhance_superres_2x_f32(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dx = i32(gid.x);
    let dy = i32(gid.y);
    let sw = params.i0;
    let sh = params.i1;
    let dw = params.i2;
    let dh = params.i3;
    if (dx >= dw || dy >= dh) { return; }
    let sx_f = (f32(dx) + 0.5) * 0.5 - 0.5;
    let sy_f = (f32(dy) + 0.5) * 0.5 - 0.5;
    let x0 = i32(floor(sx_f));
    let y0 = i32(floor(sy_f));
    let fx = sx_f - f32(x0);
    let fy = sy_f - f32(y0);

    let p00 = sample_f4_clamped(sw, sh, x0, y0);
    let p10 = sample_f4_clamped(sw, sh, x0 + 1, y0);
    let p01 = sample_f4_clamped(sw, sh, x0, y0 + 1);
    let p11 = sample_f4_clamped(sw, sh, x0 + 1, y0 + 1);

    let l00 = 0.2126 * p00.x + 0.7152 * p00.y + 0.0722 * p00.z;
    let l10 = 0.2126 * p10.x + 0.7152 * p10.y + 0.0722 * p10.z;
    let l01 = 0.2126 * p01.x + 0.7152 * p01.y + 0.0722 * p01.z;
    let l11 = 0.2126 * p11.x + 0.7152 * p11.y + 0.0722 * p11.z;
    let d_a = abs(l00 - l11);
    let d_b = abs(l10 - l01);
    let w_a = 1.0 / (d_a * d_a + 1e-4);
    let w_b = 1.0 / (d_b * d_b + 1e-4);
    let aniso = clamp(abs(d_a - d_b) / (d_a + d_b + 0.02), 0.0, 1.0);

    var col: array<vec4<f32>, 4>;
    for (var j = 0; j < 4; j = j + 1) {
        let yy = y0 + j - 1;
        col[j] = catmull4(
            fx,
            sample_f4_clamped(sw, sh, x0 - 1, yy),
            sample_f4_clamped(sw, sh, x0, yy),
            sample_f4_clamped(sw, sh, x0 + 1, yy),
            sample_f4_clamped(sw, sh, x0 + 2, yy),
        );
    }
    let bicubic = catmull4(fy, col[0], col[1], col[2], col[3]);
    let diag = (w_a * 0.5 * (p00 + p11) + w_b * 0.5 * (p10 + p01)) / (w_a + w_b);
    let blended = mix(bicubic, diag, aniso * 0.45);

    let cmin = min(min(p00, p10), min(p01, p11));
    let cmax = max(max(p00, p10), max(p01, p11));
    let clamped = clamp(blended.xyz, cmin.xyz * 0.96, cmax.xyz * 1.04 + 1e-4);
    let avg = 0.25 * (p00.xyz + p10.xyz + p01.xyz + p11.xyz);
    let rgb_out = max(clamped + (clamped - avg) * params.fp0, vec3<f32>(0.0));
    store_f32_4_dst(dy * dw + dx, vec4<f32>(rgb_out, clamp(blended.w, 0.0, 1.0)));
}
