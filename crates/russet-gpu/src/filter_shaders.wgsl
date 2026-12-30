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
