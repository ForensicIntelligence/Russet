# Third-Party Software Notices and Licenses (Russet)

Russet itself is dual-licensed under **MIT OR Apache-2.0**.
This document lists key open-source dependencies integrated into Russet and their respective licenses.

| Crate / Component | License | Purpose in Russet |
|---|---|---|
| `rustybuzz` | MIT | Pure-Rust HarfBuzz OpenType GSUB/GPOS complex script text shaping |
| `unicode-bidi` | MIT OR Apache-2.0 | Unicode Bidirectional Algorithm (UAX #9) for RTL/LTR mixed text |
| `ttf-parser` | MIT OR Apache-2.0 | TrueType / OpenType font outline extraction |
| `moxcms` | BSD-3-Clause OR Apache-2.0 | Pure-Rust ICC v2/v4 3D CLUT (`A2B0`/`B2A0`) color management engine |
| `rawler` | LGPL-2.1 | Broad Camera RAW container & sensor decoding (CR2/CR3/NEF/ARW/RAF/ORF/RW2/DNG). Full source code and build instructions for Russet are distributed alongside binaries in compliance with LGPL-2.1. |
| `jxl-oxide` | MIT OR Apache-2.0 | Pure-Rust JPEG XL decoding |
| `image` / `png` / `tiff` / `exr` / `gif` | MIT OR Apache-2.0 / BSD-3-Clause | Standard raster image codecs |
| `wgpu` / `objc2` | MIT OR Apache-2.0 | Cross-platform GPU compute (Metal, DX12, Vulkan) & native OS shells |
| `rayon` / `serde` / `tokio` | MIT OR Apache-2.0 | Parallel CPU execution, serialization, and local HTTP automation API |

Optional on-demand AI models (such as `BiRefNet-Lite`) are downloaded only upon explicit user consent and use permissive open licenses (MIT / Apache-2.0 / BSD-3-Clause). No Adobe proprietary `.dcp`, `.lcp`, CoolType, or Firefly assets are bundled in this repository.
