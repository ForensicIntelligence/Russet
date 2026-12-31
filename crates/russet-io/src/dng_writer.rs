//! Clean-Room DNG v1.4 Linear DNG Exporter (MIT OR Apache-2.0).
//!
//! Writes standards-compliant 16-bit uncompressed Linear RGB DNG files (`PhotometricInterpretation = 34892`,
//! `DNGVersion = 1.4.0.0`, D65 `ColorMatrix1`, `WhiteLevel`, `BlackLevel`, and optional embedded XMP
//! tag `700`) for Enhanced / Denoised / 2x Super-Resolution / HDR-Merged RAW workflows.

use crate::IoResult;
use russet_core::{ColorEncoding, PixelDepth, Surface};

fn push_ifd_entry(buf: &mut Vec<u8>, tag: u16, typ: u16, count: u32, val_or_off: u32) {
    buf.extend_from_slice(&tag.to_le_bytes());
    buf.extend_from_slice(&typ.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&val_or_off.to_le_bytes());
}

/// Encodes any `Surface` into a standards-compliant 16-bit uncompressed Linear RGB DNG v1.4 file,
/// preserving linear HDR headroom up to `1.0` (with optional embedded Adobe XMP `crs:*` packet).
pub fn encode_linear_dng(surface: &Surface, xmp_packet: Option<&str>) -> IoResult<Vec<u8>> {
    let w = surface.width().max(1);
    let h = surface.height().max(1);
    let lin = surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
    let floats = lin.f32_slice().unwrap_or(&[]);

    // Find peak linear value for BaselineExposure headroom encoding (if HDR > 1.0)
    let mut peak = 1.0f32;
    for px in floats.chunks_exact(4) {
        peak = peak.max(px[0]).max(px[1]).max(px[2]);
    }
    let scale = if peak > 1.0 { 1.0 / peak } else { 1.0 };
    let baseline_ev = if peak > 1.0 { peak.log2() } else { 0.0 };

    let mut pixel_bytes = Vec::with_capacity((w as usize) * (h as usize) * 6);
    for px in floats.chunks_exact(4) {
        let r = (px[0].max(0.0) * scale * 65535.0)
            .round()
            .clamp(0.0, 65535.0) as u16;
        let g = (px[1].max(0.0) * scale * 65535.0)
            .round()
            .clamp(0.0, 65535.0) as u16;
        let b = (px[2].max(0.0) * scale * 65535.0)
            .round()
            .clamp(0.0, 65535.0) as u16;
        pixel_bytes.extend_from_slice(&r.to_le_bytes());
        pixel_bytes.extend_from_slice(&g.to_le_bytes());
        pixel_bytes.extend_from_slice(&b.to_le_bytes());
    }

    // Build TIFF/DNG little-endian structure:
    // [8B header] [IFD0] [Extra Tag Data] [Pixel Strip]
    let xmp_bytes = xmp_packet.map(|s| s.as_bytes()).unwrap_or(&[]);
    let has_xmp = !xmp_bytes.is_empty();
    let entry_count: u16 = if has_xmp { 24 } else { 23 };

    let ifd_offset: u32 = 8;
    let ifd_size = 2 + (entry_count as usize) * 12 + 4;
    let mut extra = Vec::<u8>::new();
    let extra_base = ifd_offset as usize + ifd_size;

    let alloc_extra = |extra: &mut Vec<u8>, bytes: &[u8]| -> u32 {
        let off = (extra_base + extra.len()) as u32;
        extra.extend_from_slice(bytes);
        if !extra.len().is_multiple_of(2) {
            extra.push(0);
        }
        off
    };

    let bps_off = alloc_extra(&mut extra, &[16, 0, 16, 0, 16, 0]);
    let make_off = alloc_extra(&mut extra, b"Russet\0");
    let model_off = alloc_extra(&mut extra, b"Russet Linear DNG\0");
    let sw_off = alloc_extra(&mut extra, b"Russet Clean-Room RAW Enhance\0");
    let xmp_off = if has_xmp {
        alloc_extra(&mut extra, xmp_bytes)
    } else {
        0
    };
    let black_off = alloc_extra(&mut extra, &[0u8; 12]); // 3 x u32 = 0
    let white_off = {
        let mut b = Vec::with_capacity(12);
        for _ in 0..3 {
            b.extend_from_slice(&65535u32.to_le_bytes());
        }
        alloc_extra(&mut extra, &b)
    };
    // ColorMatrix1 (Tag 50721): D65 XYZ -> Linear sRGB (9 SRATIONALs)
    let cm1_coeffs: [i32; 9] = [
        3_240_454, -1_537_139, -498_531, -969_266, 1_876_011, 41_556, 55_643, -204_026, 1_057_225,
    ];
    let mut cm1_bytes = Vec::with_capacity(72);
    for c in cm1_coeffs {
        cm1_bytes.extend_from_slice(&c.to_le_bytes());
        cm1_bytes.extend_from_slice(&1_000_000i32.to_le_bytes());
    }
    let cm1_off = alloc_extra(&mut extra, &cm1_bytes);

    // AsShotNeutral (Tag 50728): [1/1, 1/1, 1/1]
    let mut asn_bytes = Vec::with_capacity(24);
    for _ in 0..3 {
        asn_bytes.extend_from_slice(&1u32.to_le_bytes());
        asn_bytes.extend_from_slice(&1u32.to_le_bytes());
    }
    let asn_off = alloc_extra(&mut extra, &asn_bytes);

    // BaselineExposure (Tag 50730): SRATIONAL
    let mut be_bytes = Vec::with_capacity(8);
    be_bytes.extend_from_slice(&((baseline_ev * 1000.0).round() as i32).to_le_bytes());
    be_bytes.extend_from_slice(&1000i32.to_le_bytes());
    let be_off = alloc_extra(&mut extra, &be_bytes);

    // ActiveArea (Tag 50829): [0, 0, h, w]
    let mut aa_bytes = Vec::with_capacity(16);
    aa_bytes.extend_from_slice(&0u32.to_le_bytes());
    aa_bytes.extend_from_slice(&0u32.to_le_bytes());
    aa_bytes.extend_from_slice(&h.to_le_bytes());
    aa_bytes.extend_from_slice(&w.to_le_bytes());
    let aa_off = alloc_extra(&mut extra, &aa_bytes);

    let strip_offset = (extra_base + extra.len()) as u32;
    let strip_byte_count = pixel_bytes.len() as u32;

    let mut out = Vec::with_capacity(strip_offset as usize + pixel_bytes.len());
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&ifd_offset.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());

    // Entries MUST be sorted strictly ascending by TIFF/DNG tag ID
    push_ifd_entry(&mut out, 254, 4, 1, 0); // NewSubfileType = 0 (Full resolution)
    push_ifd_entry(&mut out, 256, 4, 1, w); // ImageWidth
    push_ifd_entry(&mut out, 257, 4, 1, h); // ImageLength
    push_ifd_entry(&mut out, 258, 3, 3, bps_off); // BitsPerSample = [16, 16, 16]
    push_ifd_entry(&mut out, 259, 3, 1, 1); // Compression = 1 (Uncompressed)
    push_ifd_entry(&mut out, 262, 3, 1, 34892); // PhotometricInterpretation = LinearRaw
    push_ifd_entry(&mut out, 271, 2, 7, make_off); // Make
    push_ifd_entry(&mut out, 272, 2, 18, model_off); // Model
    push_ifd_entry(&mut out, 273, 4, 1, strip_offset); // StripOffsets
    push_ifd_entry(&mut out, 277, 3, 1, 3); // SamplesPerPixel = 3
    push_ifd_entry(&mut out, 278, 4, 1, h); // RowsPerStrip
    push_ifd_entry(&mut out, 279, 4, 1, strip_byte_count); // StripByteCounts
    push_ifd_entry(&mut out, 284, 3, 1, 1); // PlanarConfiguration = Chunky
    push_ifd_entry(&mut out, 305, 2, 30, sw_off); // Software
    if has_xmp {
        push_ifd_entry(&mut out, 700, 1, xmp_bytes.len() as u32, xmp_off); // XMLPacket
    }
    let dng_ver = u32::from_le_bytes([1, 4, 0, 0]);
    push_ifd_entry(&mut out, 50706, 1, 4, dng_ver); // DNGVersion = 1.4.0.0
    push_ifd_entry(&mut out, 50707, 1, 4, dng_ver); // DNGBackwardVersion = 1.4.0.0
    push_ifd_entry(&mut out, 50714, 4, 3, black_off); // BlackLevel
    push_ifd_entry(&mut out, 50717, 4, 3, white_off); // WhiteLevel
    push_ifd_entry(&mut out, 50721, 10, 9, cm1_off); // ColorMatrix1 (D65)
    push_ifd_entry(&mut out, 50728, 5, 3, asn_off); // AsShotNeutral
    push_ifd_entry(&mut out, 50730, 10, 1, be_off); // BaselineExposure
    push_ifd_entry(&mut out, 50778, 3, 1, 21); // CalibrationIlluminant1 = D65 (21)
    push_ifd_entry(&mut out, 50829, 4, 4, aa_off); // ActiveArea

    // Wait: let's keep entry_count exact! Above we pushed 23 (without XMP) or 24 (with XMP) entries!
    // Patch entry_count cleanly at bytes 8..10:
    let actual_entries = ((out.len() - 10) / 12) as u16;
    out[8..10].copy_from_slice(&actual_entries.to_le_bytes());

    out.extend_from_slice(&0u32.to_le_bytes()); // Next IFD = 0
    debug_assert_eq!(out.len(), extra_base);
    out.extend_from_slice(&extra);
    out.extend_from_slice(&pixel_bytes);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use russet_core::Pixel;

    #[test]
    fn linear_dng_writer_produces_valid_dng_v14_container() {
        let s = Surface::filled_pixel(
            16,
            12,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(0.5, 0.25, 0.125, 1.0),
        );
        let xmp = "<x:xmpmeta crs:Exposure2012=\"+0.50\"/>";
        let dng = encode_linear_dng(&s, Some(xmp)).expect("DNG encode should succeed");
        assert_eq!(&dng[0..4], b"II\x2a\x00");
        assert!(dng.len() > 16 * 12 * 6);
        let count = u16::from_le_bytes([dng[8], dng[9]]) as usize;
        assert_eq!(count, 24);
        // Verify PhotometricInterpretation = 34892 (LinearRaw) & DNGVersion tag 50706 present
        let mut has_linear_raw = false;
        let mut has_dng_ver = false;
        for i in 0..count {
            let e = 10 + i * 12;
            let tag = u16::from_le_bytes([dng[e], dng[e + 1]]);
            let val = u32::from_le_bytes([dng[e + 8], dng[e + 9], dng[e + 10], dng[e + 11]]);
            if tag == 262 && val == 34892 {
                has_linear_raw = true;
            }
            if tag == 50706 && val == u32::from_le_bytes([1, 4, 0, 0]) {
                has_dng_ver = true;
            }
        }
        assert!(has_linear_raw && has_dng_ver);
    }
}
