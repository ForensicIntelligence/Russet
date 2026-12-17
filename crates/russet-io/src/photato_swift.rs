//! Cross-loader for Swift Photato native `.photato` archives (`PHOTATO\0` chunked v11–v62,
//! indexed v63+, and legacy `bplist00` binary property list containers).
//!
//! Allows Russet (Rust) to transparently open `.photato` documents authored in macOS
//! Swift Photato alongside Russet's own portable ZIP `russet-photato-v1` archives.

use std::collections::HashMap;
use std::io::Read;

use flate2::read::ZlibDecoder;
use plist::Value;
use russet_core::{BlendMode, ColorEncoding, ColorMode, Document, PixelDepth, Surface};
use sha2::{Digest, Sha256};

use crate::error::{IoError, IoResult};

const SWIFT_MAGIC: &[u8; 8] = b"PHOTATO\0";
const BPLIST_MAGIC: &[u8; 6] = b"bplist";
const FOOTER_SIZE: usize = 56;
const TILE_SIDE: usize = 256;
const TILE_BYTES: usize = TILE_SIDE * TILE_SIDE * 16;

type BlobRangeMap = HashMap<String, (usize, usize)>;

/// Returns `true` if `bytes` is a Swift Photato native binary/plist archive.
pub fn is_swift_photato_archive(bytes: &[u8]) -> bool {
    (bytes.len() >= 16 && &bytes[0..8] == SWIFT_MAGIC)
        || (bytes.len() >= 8 && &bytes[0..6] == BPLIST_MAGIC)
}

/// Decodes a Swift Photato `.photato` binary/bplist archive into a `russet_core::Document`.
pub fn decode_swift_photato(bytes: &[u8]) -> IoResult<Document> {
    let (manifest_bytes, blobs) = if bytes.len() >= 16 && &bytes[0..8] == SWIFT_MAGIC {
        extract_chunked_manifest_and_blobs(bytes)?
    } else if bytes.len() >= 8 && &bytes[0..6] == BPLIST_MAGIC {
        (bytes, HashMap::new())
    } else {
        return Err(IoError::InvalidFormat(
            "not a Swift Photato native archive".into(),
        ));
    };

    let root: Value = plist::from_bytes(manifest_bytes)
        .map_err(|e| IoError::InvalidFormat(format!("invalid Swift Photato plist: {e}")))?;

    let root_dict = root
        .as_dictionary()
        .ok_or_else(|| IoError::InvalidFormat("Swift Photato plist root is not a dict".into()))?;

    // Collect chunked blob table from `blobs` array (v11-v62) OR B-tree `index` catalog (v63+)
    let mut blob_map: HashMap<String, (usize, usize)> = blobs;
    if let Some(arr) = root_dict.get("blobs").and_then(Value::as_array) {
        for item in arr {
            if let Some(d) = item.as_dictionary() {
                if let (Some(dig), Some(off), Some(len)) = (
                    d.get("digest").and_then(Value::as_string),
                    d.get("offset").and_then(Value::as_unsigned_integer),
                    d.get("length").and_then(Value::as_unsigned_integer),
                ) {
                    blob_map.insert(dig.to_string(), (off as usize, len as usize));
                }
            }
        }
    }
    if let Some(idx_dict) = root_dict.get("index").and_then(Value::as_dictionary) {
        load_v63_btree_index(bytes, idx_dict, &mut blob_map)?;
    }

    let doc_dict = root_dict
        .get("document")
        .and_then(Value::as_dictionary)
        .unwrap_or(root_dict);

    let width = doc_dict
        .get("width")
        .and_then(Value::as_unsigned_integer)
        .unwrap_or(1)
        .clamp(1, 300_000) as u32;
    let height = doc_dict
        .get("height")
        .and_then(Value::as_unsigned_integer)
        .unwrap_or(1)
        .clamp(1, 300_000) as u32;
    let name = doc_dict
        .get("name")
        .and_then(Value::as_string)
        .unwrap_or("Imported Photato")
        .to_string();
    let dpi = doc_dict
        .get("dpi")
        .or_else(|| doc_dict.get("resolution"))
        .and_then(Value::as_real)
        .unwrap_or(72.0) as f32;

    let mut doc = Document::new_with_format(
        name,
        width,
        height,
        ColorMode::Rgb,
        PixelDepth::U8,
        ColorEncoding::SRgb,
    );
    doc.dpi = dpi;

    let mut added_any = false;
    if let Some(layers) = doc_dict.get("layers").and_then(Value::as_array) {
        for (idx, layer_val) in layers.iter().enumerate() {
            let Some(ld) = layer_val.as_dictionary() else {
                continue;
            };
            let lname = ld
                .get("name")
                .and_then(Value::as_string)
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Layer {}", idx + 1));
            let visible = ld
                .get("visible")
                .or_else(|| ld.get("isVisible"))
                .and_then(Value::as_boolean)
                .unwrap_or(true);
            let opacity = ld
                .get("opacity")
                .and_then(Value::as_real)
                .unwrap_or(1.0)
                .clamp(0.0, 1.0) as f32;
            let blend_str = ld
                .get("blendMode")
                .and_then(Value::as_string)
                .unwrap_or("normal");
            let blend_mode = parse_swift_blend_mode(blend_str);

            let surf = decode_swift_layer_surface(ld, width, height, bytes, &blob_map)?;
            let id = doc.add_raster_layer(lname, surf, None);
            if let Some(layer) = doc.layer_mut(id) {
                layer.visible = visible;
                layer.opacity = opacity;
                layer.blend_mode = blend_mode;
            }
            added_any = true;
        }
    }

    if !added_any {
        doc.add_background_layer(Surface::filled(width, height, [255, 255, 255, 255]));
    }
    Ok(doc)
}

fn extract_chunked_manifest_and_blobs(bytes: &[u8]) -> IoResult<(&[u8], BlobRangeMap)> {
    if bytes.len() < 16 + FOOTER_SIZE {
        return Err(IoError::InvalidFormat(
            "Swift Photato archive truncated".into(),
        ));
    }
    let footer = &bytes[bytes.len() - FOOTER_SIZE..];
    if !footer.starts_with(b"PHTEND") {
        return Err(IoError::InvalidFormat(
            "Swift Photato archive missing PHTEND footer".into(),
        ));
    }
    let offset = u64::from_le_bytes(footer[8..16].try_into().unwrap()) as usize;
    let length = u64::from_le_bytes(footer[16..24].try_into().unwrap()) as usize;
    let expected_sha = &footer[24..56];
    if offset < 16 || offset.saturating_add(length) > bytes.len() - FOOTER_SIZE {
        return Err(IoError::CorruptData(
            "Swift Photato manifest range out of bounds".into(),
        ));
    }
    let manifest = &bytes[offset..offset + length];
    let digest = Sha256::digest(manifest);
    if digest.as_slice() != expected_sha {
        return Err(IoError::CorruptData(
            "Swift Photato manifest SHA-256 checksum mismatch".into(),
        ));
    }
    Ok((manifest, HashMap::new()))
}

fn decode_swift_layer_surface(
    ld: &plist::Dictionary,
    doc_w: u32,
    doc_h: u32,
    archive_bytes: &[u8],
    blobs: &HashMap<String, (usize, usize)>,
) -> IoResult<Surface> {
    let surf_dict = ld
        .get("surface")
        .or_else(|| ld.get("raster"))
        .and_then(Value::as_dictionary);

    // Default fill pixel if specified
    let mut fill = [0u8; 4];
    if let Some(sd) = surf_dict {
        if let Some(dp) = sd.get("defaultPixel").and_then(Value::as_data) {
            if dp.len() == 16 {
                fill = f32_rgba_to_u8(dp);
            }
        }
    }
    let mut surface = Surface::filled(doc_w, doc_h, fill);

    // Inline flat RGBA8 bytes (legacy v1-v10 bplist archives)
    if let Some(raw_rgba) = ld
        .get("rgba8")
        .or_else(|| surf_dict.and_then(|s| s.get("rgba8")))
        .and_then(Value::as_data)
    {
        if raw_rgba.len() == (doc_w as usize) * (doc_h as usize) * 4 {
            return Surface::from_rgba8(doc_w, doc_h, raw_rgba.to_vec())
                .map_err(|e| IoError::InvalidFormat(e.into()));
        }
    }

    // Chunked 256×256 Float32 RGBA tiles (`TileArchive` format: 0=raw, 1=zlib)
    let tiles_val = surf_dict
        .and_then(|s| s.get("tiles"))
        .or_else(|| ld.get("tiles"));
    if let Some(tiles) = tiles_val.and_then(Value::as_array) {
        for tile in tiles {
            let Some(td) = tile.as_dictionary() else {
                continue;
            };
            let tx = td
                .get("x")
                .or_else(|| td.get("tileX"))
                .and_then(Value::as_unsigned_integer)
                .unwrap_or(0) as u32;
            let ty = td
                .get("y")
                .or_else(|| td.get("tileY"))
                .and_then(Value::as_unsigned_integer)
                .unwrap_or(0) as u32;

            let raw_blob: Option<&[u8]> =
                if let Some(data) = td.get("data").and_then(Value::as_data) {
                    Some(data)
                } else if let Some(dig) = td.get("digest").and_then(Value::as_string) {
                    blobs
                        .get(dig)
                        .and_then(|&(off, len)| archive_bytes.get(off..off + len))
                } else {
                    None
                };

            if let Some(blob) = raw_blob {
                let tile_f32 = decode_tile_archive_blob(blob)?;
                let base_x = tx * TILE_SIDE as u32;
                let base_y = ty * TILE_SIDE as u32;
                for py in 0..TILE_SIDE as u32 {
                    let dy = base_y + py;
                    if dy >= doc_h {
                        break;
                    }
                    for px in 0..TILE_SIDE as u32 {
                        let dx = base_x + px;
                        if dx >= doc_w {
                            break;
                        }
                        let off = ((py as usize) * TILE_SIDE + px as usize) * 16;
                        surface.set_pixel(dx, dy, f32_rgba_to_u8(&tile_f32[off..off + 16]));
                    }
                }
            }
        }
    }
    Ok(surface)
}

fn decode_tile_archive_blob(blob: &[u8]) -> IoResult<Vec<u8>> {
    if blob.is_empty() {
        return Err(IoError::CorruptData("empty Swift TileArchive blob".into()));
    }
    match blob[0] {
        0 => {
            if blob.len() != TILE_BYTES + 1 {
                return Err(IoError::CorruptData(
                    "truncated uncompressed Swift TileArchive tile".into(),
                ));
            }
            Ok(blob[1..].to_vec())
        }
        1 => {
            let mut z = ZlibDecoder::new(&blob[1..]);
            let mut out = Vec::with_capacity(TILE_BYTES);
            z.read_to_end(&mut out)?;
            if out.len() != TILE_BYTES {
                return Err(IoError::CorruptData(
                    "decompressed Swift TileArchive size mismatch".into(),
                ));
            }
            Ok(out)
        }
        other => Err(IoError::Unsupported(format!(
            "unsupported Swift TileArchive compression tag {other}"
        ))),
    }
}

#[inline]
fn f32_rgba_to_u8(b: &[u8]) -> [u8; 4] {
    let ch = |o: usize| -> u8 {
        let v = f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    [ch(0), ch(4), ch(8), ch(12)]
}

fn parse_swift_blend_mode(s: &str) -> BlendMode {
    let norm = s.to_ascii_lowercase().replace([' ', '_', '-'], "");
    match norm.as_str() {
        "dissolve" => BlendMode::Dissolve,
        "darken" => BlendMode::Darken,
        "multiply" => BlendMode::Multiply,
        "colorburn" => BlendMode::ColorBurn,
        "linearburn" => BlendMode::LinearBurn,
        "darkercolor" => BlendMode::DarkerColor,
        "lighten" => BlendMode::Lighten,
        "screen" => BlendMode::Screen,
        "colordodge" => BlendMode::ColorDodge,
        "lineardodge" | "add" => BlendMode::LinearDodge,
        "lightercolor" => BlendMode::LighterColor,
        "overlay" => BlendMode::Overlay,
        "softlight" => BlendMode::SoftLight,
        "hardlight" => BlendMode::HardLight,
        "vividlight" => BlendMode::VividLight,
        "linearlight" => BlendMode::LinearLight,
        "pinlight" => BlendMode::PinLight,
        "hardmix" => BlendMode::HardMix,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "subtract" => BlendMode::Subtract,
        "divide" => BlendMode::Divide,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

/// Traverses Swift Photato v63+ `NativeBlobIndex` (`PHTIDX01`) postorder B-tree and registers
/// `"b<ordinal>"` blob byte ranges into `blob_map`.
fn load_v63_btree_index(
    archive: &[u8],
    catalog: &plist::Dictionary,
    blob_map: &mut BlobRangeMap,
) -> IoResult<()> {
    let payload_end = catalog
        .get("payloadEnd")
        .and_then(Value::as_unsigned_integer)
        .unwrap_or(16) as usize;
    let Some(root) = catalog.get("root").and_then(Value::as_dictionary) else {
        return Ok(());
    };
    let root_off = root
        .get("offset")
        .and_then(Value::as_unsigned_integer)
        .unwrap_or(0) as usize;
    let root_len = root
        .get("length")
        .and_then(Value::as_unsigned_integer)
        .unwrap_or(0) as usize;
    walk_btree_node(archive, payload_end, root_off, root_len, blob_map)
}

fn walk_btree_node(
    archive: &[u8],
    index_base: usize,
    node_rel_off: usize,
    node_len: usize,
    blob_map: &mut BlobRangeMap,
) -> IoResult<()> {
    let start = index_base.saturating_add(node_rel_off);
    let end = start.saturating_add(node_len);
    let node = archive
        .get(start..end)
        .ok_or_else(|| IoError::CorruptData("Swift v63 B-tree node out of bounds".into()))?;
    if node.len() < 32 || &node[0..8] != b"PHTIDX01" {
        return Err(IoError::InvalidFormat(
            "Swift v63 B-tree node invalid magic".into(),
        ));
    }
    let level = u32::from_le_bytes(node[8..12].try_into().unwrap());
    let entries = u32::from_le_bytes(node[12..16].try_into().unwrap()) as usize;
    let first = u64::from_le_bytes(node[16..24].try_into().unwrap());
    if level == 0 {
        // Leaf: 48 bytes per record (offset: u64, length: u64, sha256: [u8; 32])
        for i in 0..entries {
            let p = 32 + i * 48;
            if p + 48 > node.len() {
                break;
            }
            let off = u64::from_le_bytes(node[p..p + 8].try_into().unwrap()) as usize;
            let len = u64::from_le_bytes(node[p + 8..p + 16].try_into().unwrap()) as usize;
            blob_map.insert(format!("b{}", first + i as u64), (off, len));
        }
    } else {
        // Branch: 80 bytes per child reference (offset: u64, length: u32, level: u32, first: u64, count: u64, spanStart: u64, spanEnd: u64, digest: 32)
        for i in 0..entries {
            let p = 32 + i * 80;
            if p + 80 > node.len() {
                break;
            }
            let child_off = u64::from_le_bytes(node[p..p + 8].try_into().unwrap()) as usize;
            let child_len = u32::from_le_bytes(node[p + 8..p + 12].try_into().unwrap()) as usize;
            walk_btree_node(archive, index_base, child_off, child_len, blob_map)?;
        }
    }
    Ok(())
}
