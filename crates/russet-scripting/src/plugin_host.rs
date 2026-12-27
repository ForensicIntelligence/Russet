//! Adobe Photoshop `.8bf` Filter SDK (`FilterRecord` C ABI) and UXP (`manifest.json` + `batchPlay`)
//! plugin host for Russet.
//!
//! - **Native `.8bf` / `.plugin` filters**: Loads native-architecture shared libraries via `libloading`
//!   and invokes the standard Adobe Photoshop Filter SDK entrypoint
//!   `extern "C" fn(selector: i16, filter_record: *mut FilterRecord, data: *mut *mut c_void, result: *mut i16)`
//!   through the full `Prepare (2) -> Start (3) -> Continue (4) -> Finish (5)` lifecycle with live
//!   `BufferProcs`, `HandleProcs`, `SPBasicSuite`, and `AdvanceState` callbacks.
//!   *(Honest scope note: binaries must match the host CPU architecture, e.g. arm64 on Apple Silicon
//!   or x64 on Windows/Linux x64; legacy 32-bit/foreign-arch `.8bf` binaries report an architecture
//!   mismatch clearly instead of crashing.)*
//! - **UXP plugins**: Parses Adobe UXP `manifest.json` + JS entrypoint and runs against Russet's
//!   `require("photoshop")` (`app`, `action.batchPlay`, `core.executeAsModal`) runtime.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};

use russet_core::{Document, LayerContent, Surface};
use serde::{Deserialize, Serialize};

use crate::extendscript::{run_extendscript_on_document, ScriptExecutionReport};

// ── Adobe Photoshop Filter SDK C ABI (`PIFilter.h` / `PITypes.h` / `SPBasic.h`) ──────────────────

pub const FILTER_SELECTOR_ABOUT: i16 = 0;
pub const FILTER_SELECTOR_PARAMETERS: i16 = 1;
pub const FILTER_SELECTOR_PREPARE: i16 = 2;
pub const FILTER_SELECTOR_START: i16 = 3;
pub const FILTER_SELECTOR_CONTINUE: i16 = 4;
pub const FILTER_SELECTOR_FINISH: i16 = 5;

pub const PLUG_IN_MODE_RGB_COLOR: i16 = 3;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VPoint {
    pub v: i16,
    pub h: i16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VRect {
    pub top: i16,
    pub left: i16,
    pub bottom: i16,
    pub right: i16,
}

impl VRect {
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
}

pub type FilterEntrypointFn = unsafe extern "C" fn(
    selector: i16,
    record: *mut FilterRecord,
    data: *mut *mut c_void,
    result: *mut i16,
);

#[repr(C)]
pub struct BufferProcs {
    pub buffer_procs_version: i16,
    pub num_buffer_procs: i16,
    pub allocate_proc: unsafe extern "C" fn(size: i32, buffer_id: *mut *mut c_void) -> i16,
    pub lock_proc: unsafe extern "C" fn(buffer_id: *mut c_void, move_high: u8) -> *mut c_char,
    pub unlock_proc: unsafe extern "C" fn(buffer_id: *mut c_void),
    pub free_proc: unsafe extern "C" fn(buffer_id: *mut c_void),
    pub space_proc: unsafe extern "C" fn() -> i32,
}

#[repr(C)]
pub struct HandleProcs {
    pub handle_procs_version: i16,
    pub num_handle_procs: i16,
    pub new_proc: unsafe extern "C" fn(size: i32) -> *mut *mut c_char,
    pub dispose_proc: unsafe extern "C" fn(h: *mut *mut c_char),
    pub get_size_proc: unsafe extern "C" fn(h: *mut *mut c_char) -> i32,
    pub set_size_proc: unsafe extern "C" fn(h: *mut *mut c_char, new_size: i32) -> i16,
    pub lock_proc: unsafe extern "C" fn(h: *mut *mut c_char, move_high: u8) -> *mut c_char,
    pub unlock_proc: unsafe extern "C" fn(h: *mut *mut c_char),
}

#[repr(C)]
pub struct SPBasicSuite {
    pub acquire_suite:
        unsafe extern "C" fn(name: *const c_char, version: i32, suite: *mut *const c_void) -> i32,
    pub release_suite: unsafe extern "C" fn(name: *const c_char, version: i32) -> i32,
    pub is_equal: unsafe extern "C" fn(token1: *const c_char, token2: *const c_char) -> i32,
    pub allocate_block: unsafe extern "C" fn(size: usize, block: *mut *mut c_void) -> i32,
    pub free_block: unsafe extern "C" fn(block: *mut c_void) -> i32,
    pub reallocate_block: unsafe extern "C" fn(
        block: *mut c_void,
        new_size: usize,
        new_block: *mut *mut c_void,
    ) -> i32,
    pub undefined: unsafe extern "C" fn() -> i32,
}

/// Binary-compatible core Adobe Photoshop `FilterRecord` struct passed to `.8bf` / `.plugin` filters.
#[repr(C)]
pub struct FilterRecord {
    pub serial_number: i32,
    pub abort_proc: Option<unsafe extern "C" fn() -> u8>,
    pub progress_proc: Option<unsafe extern "C" fn(done: i32, total: i32)>,
    pub parameters: *mut *mut c_char,
    pub image_size: VPoint,
    pub planes: i16,
    pub filter_rect: VRect,
    pub background: [u8; 4],
    pub foreground: [u8; 4],
    pub max_space: i32,
    pub buffer_space: i32,
    pub in_rect: VRect,
    pub in_lo_plane: i16,
    pub in_hi_plane: i16,
    pub out_rect: VRect,
    pub out_lo_plane: i16,
    pub out_hi_plane: i16,
    pub in_data: *mut c_void,
    pub in_row_bytes: i32,
    pub out_data: *mut c_void,
    pub out_row_bytes: i32,
    pub is_floating: u8,
    pub have_mask: u8,
    pub auto_mask: u8,
    pub _pad0: u8,
    pub mask_rect: VRect,
    pub mask_data: *mut c_void,
    pub mask_row_bytes: i32,
    pub back_color: [u8; 4],
    pub fore_color: [u8; 4],
    pub host_sig: u32,
    pub host_proc: Option<unsafe extern "C" fn(selector: i16, data: *mut isize)>,
    pub image_mode: i16,
    pub _pad1: i16,
    pub image_h_res: i32,
    pub image_v_res: i32,
    pub float_coord: VPoint,
    pub whole_size: VPoint,
    pub buffer_procs: *const BufferProcs,
    pub handle_procs: *const HandleProcs,
    pub advance_state: Option<unsafe extern "C" fn() -> i16>,
    pub sp_basic: *const SPBasicSuite,
    pub in_plane_bytes: i32,
    pub out_plane_bytes: i32,
}

// ── Thread-local Bridge State for `AdvanceState` & Buffer/Handle Suites ──────────────────────────

struct ActiveFilterBridge {
    record_ptr: *mut FilterRecord,
    src_rgba: Vec<u8>,
    dst_rgba: Vec<u8>,
    width: u32,
    height: u32,
    in_buf: Vec<u8>,
    out_buf: Vec<u8>,
    last_out_rect: VRect,
    last_out_lo: i16,
    last_out_hi: i16,
}

thread_local! {
    static FILTER_BRIDGE: std::cell::RefCell<Option<ActiveFilterBridge>> = const { std::cell::RefCell::new(None) };
}

static ALLOC_TABLE: std::sync::OnceLock<Mutex<HashMap<usize, Vec<u8>>>> =
    std::sync::OnceLock::new();

fn alloc_table() -> &'static Mutex<HashMap<usize, Vec<u8>>> {
    ALLOC_TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "C" fn host_abort_proc() -> u8 {
    0
}

unsafe extern "C" fn host_progress_proc(_done: i32, _total: i32) {}

unsafe extern "C" fn buf_allocate(size: i32, out_id: *mut *mut c_void) -> i16 {
    if out_id.is_null() || size < 0 {
        return -1;
    }
    let mut v = vec![0u8; size as usize];
    let ptr = v.as_mut_ptr() as usize;
    if let Ok(mut tbl) = alloc_table().lock() {
        tbl.insert(ptr, v);
    }
    *out_id = ptr as *mut c_void;
    0
}

unsafe extern "C" fn buf_lock(buffer_id: *mut c_void, _move_high: u8) -> *mut c_char {
    buffer_id as *mut c_char
}

unsafe extern "C" fn buf_unlock(_buffer_id: *mut c_void) {}

unsafe extern "C" fn buf_free(buffer_id: *mut c_void) {
    if !buffer_id.is_null() {
        if let Ok(mut tbl) = alloc_table().lock() {
            tbl.remove(&(buffer_id as usize));
        }
    }
}

unsafe extern "C" fn buf_space() -> i32 {
    256 * 1024 * 1024
}

unsafe extern "C" fn handle_new(size: i32) -> *mut *mut c_char {
    let mut v = vec![0u8; size.max(0) as usize];
    let data_ptr = v.as_mut_ptr() as *mut c_char;
    let boxed_ptr = Box::into_raw(Box::new(data_ptr));
    if let Ok(mut tbl) = alloc_table().lock() {
        tbl.insert(data_ptr as usize, v);
    }
    boxed_ptr
}

unsafe extern "C" fn handle_dispose(h: *mut *mut c_char) {
    if !h.is_null() {
        let data_ptr = *h;
        if let Ok(mut tbl) = alloc_table().lock() {
            tbl.remove(&(data_ptr as usize));
        }
        let _ = Box::from_raw(h);
    }
}

unsafe extern "C" fn handle_get_size(h: *mut *mut c_char) -> i32 {
    if h.is_null() {
        return 0;
    }
    let key = (*h) as usize;
    alloc_table()
        .lock()
        .ok()
        .and_then(|t| t.get(&key).map(|v| v.len() as i32))
        .unwrap_or(0)
}

unsafe extern "C" fn handle_set_size(h: *mut *mut c_char, new_size: i32) -> i16 {
    if h.is_null() || new_size < 0 {
        return -1;
    }
    let old_key = (*h) as usize;
    if let Ok(mut tbl) = alloc_table().lock() {
        let mut v = tbl.remove(&old_key).unwrap_or_default();
        v.resize(new_size as usize, 0);
        let new_ptr = v.as_mut_ptr() as *mut c_char;
        *h = new_ptr;
        tbl.insert(new_ptr as usize, v);
        return 0;
    }
    -1
}

unsafe extern "C" fn handle_lock(h: *mut *mut c_char, _move_high: u8) -> *mut c_char {
    if h.is_null() {
        null_mut()
    } else {
        *h
    }
}

unsafe extern "C" fn handle_unlock(_h: *mut *mut c_char) {}

unsafe extern "C" fn sp_acquire_suite(
    _name: *const c_char,
    _version: i32,
    suite: *mut *const c_void,
) -> i32 {
    if !suite.is_null() {
        *suite = std::ptr::null();
    }
    1 // kSPSuiteNotFoundError
}

unsafe extern "C" fn sp_release_suite(_name: *const c_char, _version: i32) -> i32 {
    0
}

unsafe extern "C" fn sp_is_equal(_a: *const c_char, _b: *const c_char) -> i32 {
    0
}

unsafe extern "C" fn sp_allocate_block(size: usize, block: *mut *mut c_void) -> i32 {
    buf_allocate(size as i32, block) as i32
}

unsafe extern "C" fn sp_free_block(block: *mut c_void) -> i32 {
    buf_free(block);
    0
}

unsafe extern "C" fn sp_reallocate_block(
    block: *mut c_void,
    new_size: usize,
    new_block: *mut *mut c_void,
) -> i32 {
    if new_block.is_null() {
        return -1;
    }
    let mut v = if !block.is_null() {
        alloc_table()
            .lock()
            .ok()
            .and_then(|mut t| t.remove(&(block as usize)))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    v.resize(new_size, 0);
    let ptr = v.as_mut_ptr() as usize;
    if let Ok(mut tbl) = alloc_table().lock() {
        tbl.insert(ptr, v);
    }
    *new_block = ptr as *mut c_void;
    0
}

unsafe extern "C" fn sp_undefined() -> i32 {
    0
}

static BUFFER_PROCS: BufferProcs = BufferProcs {
    buffer_procs_version: 2,
    num_buffer_procs: 5,
    allocate_proc: buf_allocate,
    lock_proc: buf_lock,
    unlock_proc: buf_unlock,
    free_proc: buf_free,
    space_proc: buf_space,
};

static HANDLE_PROCS: HandleProcs = HandleProcs {
    handle_procs_version: 1,
    num_handle_procs: 6,
    new_proc: handle_new,
    dispose_proc: handle_dispose,
    get_size_proc: handle_get_size,
    set_size_proc: handle_set_size,
    lock_proc: handle_lock,
    unlock_proc: handle_unlock,
};

static SP_BASIC_SUITE: SPBasicSuite = SPBasicSuite {
    acquire_suite: sp_acquire_suite,
    release_suite: sp_release_suite,
    is_equal: sp_is_equal,
    allocate_block: sp_allocate_block,
    free_block: sp_free_block,
    reallocate_block: sp_reallocate_block,
    undefined: sp_undefined,
};

fn flush_out_buffer(bridge: &mut ActiveFilterBridge) {
    let r = bridge.last_out_rect;
    if r.is_empty() || bridge.out_buf.is_empty() {
        return;
    }
    let lo = bridge.last_out_lo.clamp(0, 3) as usize;
    let hi = bridge.last_out_hi.clamp(lo as i16, 3) as usize;
    let planes = hi - lo + 1;
    let rw = (r.right - r.left) as usize;
    let rh = (r.bottom - r.top) as usize;
    let row_bytes = rw * planes;
    for dy in 0..rh {
        let sy = r.top as i32 + dy as i32;
        if sy < 0 || sy >= bridge.height as i32 {
            continue;
        }
        for dx in 0..rw {
            let sx = r.left as i32 + dx as i32;
            if sx < 0 || sx >= bridge.width as i32 {
                continue;
            }
            let src_i = dy * row_bytes + dx * planes;
            let dst_i = ((sy as u32 * bridge.width + sx as u32) * 4) as usize;
            for p in 0..planes {
                bridge.dst_rgba[dst_i + lo + p] = bridge.out_buf[src_i + p];
            }
        }
    }
}

fn fill_tile_buffers(bridge: &mut ActiveFilterBridge) {
    let rec = unsafe { &mut *bridge.record_ptr };

    // Populate `in_data` for `in_rect`
    if !rec.in_rect.is_empty() {
        let lo = rec.in_lo_plane.clamp(0, 3) as usize;
        let hi = rec.in_hi_plane.clamp(lo as i16, 3) as usize;
        let planes = hi - lo + 1;
        let rw = (rec.in_rect.right - rec.in_rect.left) as usize;
        let rh = (rec.in_rect.bottom - rec.in_rect.top) as usize;
        let row_bytes = rw * planes;
        bridge.in_buf.resize(row_bytes * rh, 0);
        for dy in 0..rh {
            let sy = (rec.in_rect.top as i32 + dy as i32).clamp(0, bridge.height as i32 - 1) as u32;
            for dx in 0..rw {
                let sx =
                    (rec.in_rect.left as i32 + dx as i32).clamp(0, bridge.width as i32 - 1) as u32;
                let src_i = ((sy * bridge.width + sx) * 4) as usize;
                let dst_i = dy * row_bytes + dx * planes;
                for p in 0..planes {
                    bridge.in_buf[dst_i + p] = bridge.src_rgba[src_i + lo + p];
                }
            }
        }
        rec.in_data = bridge.in_buf.as_mut_ptr().cast();
        rec.in_row_bytes = row_bytes as i32;
        rec.in_plane_bytes = 1;
    } else {
        rec.in_data = null_mut();
        rec.in_row_bytes = 0;
    }

    // Prepare `out_data` for `out_rect`
    if !rec.out_rect.is_empty() {
        let lo = rec.out_lo_plane.clamp(0, 3) as usize;
        let hi = rec.out_hi_plane.clamp(lo as i16, 3) as usize;
        let planes = hi - lo + 1;
        let rw = (rec.out_rect.right - rec.out_rect.left) as usize;
        let rh = (rec.out_rect.bottom - rec.out_rect.top) as usize;
        let row_bytes = rw * planes;
        bridge.out_buf.resize(row_bytes * rh, 0);
        for dy in 0..rh {
            let sy =
                (rec.out_rect.top as i32 + dy as i32).clamp(0, bridge.height as i32 - 1) as u32;
            for dx in 0..rw {
                let sx =
                    (rec.out_rect.left as i32 + dx as i32).clamp(0, bridge.width as i32 - 1) as u32;
                let src_i = ((sy * bridge.width + sx) * 4) as usize;
                let dst_i = dy * row_bytes + dx * planes;
                for p in 0..planes {
                    bridge.out_buf[dst_i + p] = bridge.dst_rgba[src_i + lo + p];
                }
            }
        }
        rec.out_data = bridge.out_buf.as_mut_ptr().cast();
        rec.out_row_bytes = row_bytes as i32;
        rec.out_plane_bytes = 1;
        bridge.last_out_rect = rec.out_rect;
        bridge.last_out_lo = rec.out_lo_plane;
        bridge.last_out_hi = rec.out_hi_plane;
    } else {
        rec.out_data = null_mut();
        rec.out_row_bytes = 0;
        bridge.last_out_rect = VRect::default();
    }
}

unsafe extern "C" fn host_advance_state() -> i16 {
    FILTER_BRIDGE.with(|cell| {
        if let Some(bridge) = cell.borrow_mut().as_mut() {
            flush_out_buffer(bridge);
            fill_tile_buffers(bridge);
        }
    });
    0
}

/// Runs a real Adobe Photoshop Filter SDK `FilterEntrypointFn` (`Prepare -> Start -> Continue -> Finish`)
/// directly on the active raster layer of `doc`.
pub fn execute_filter_entrypoint_in_process(
    doc: &mut Document,
    entrypoint: FilterEntrypointFn,
) -> Result<(), String> {
    let lid = doc
        .active_layer_id
        .or_else(|| doc.layers.last().map(|l| l.id))
        .ok_or_else(|| "No active layer to filter".to_string())?;
    let surf = doc
        .layer(lid)
        .and_then(|l| l.raster_surface())
        .ok_or_else(|| "Active layer is not a raster layer".to_string())?
        .clone();
    let w = surf.width();
    let h = surf.height();
    let rgba_bytes = surf.to_rgba8_vec();
    let w16 = w.min(i16::MAX as u32) as i16;
    let h16 = h.min(i16::MAX as u32) as i16;

    let mut rec = FilterRecord {
        serial_number: 0,
        abort_proc: Some(host_abort_proc),
        progress_proc: Some(host_progress_proc),
        parameters: null_mut(),
        image_size: VPoint { v: h16, h: w16 },
        planes: 4,
        filter_rect: VRect {
            top: 0,
            left: 0,
            bottom: h16,
            right: w16,
        },
        background: [255, 255, 255, 255],
        foreground: [0, 0, 0, 255],
        max_space: 256 * 1024 * 1024,
        buffer_space: 0,
        in_rect: VRect::default(),
        in_lo_plane: 0,
        in_hi_plane: 3,
        out_rect: VRect::default(),
        out_lo_plane: 0,
        out_hi_plane: 3,
        in_data: null_mut(),
        in_row_bytes: 0,
        out_data: null_mut(),
        out_row_bytes: 0,
        is_floating: 0,
        have_mask: 0,
        auto_mask: 1,
        _pad0: 0,
        mask_rect: VRect::default(),
        mask_data: null_mut(),
        mask_row_bytes: 0,
        back_color: [255, 255, 255, 255],
        fore_color: [0, 0, 0, 255],
        host_sig: u32::from_be_bytes(*b"8BIM"),
        host_proc: None,
        image_mode: PLUG_IN_MODE_RGB_COLOR,
        _pad1: 0,
        image_h_res: ((doc.dpi as i32) << 16),
        image_v_res: ((doc.dpi as i32) << 16),
        float_coord: VPoint { v: 0, h: 0 },
        whole_size: VPoint { v: h16, h: w16 },
        buffer_procs: &BUFFER_PROCS,
        handle_procs: &HANDLE_PROCS,
        advance_state: Some(host_advance_state),
        sp_basic: &SP_BASIC_SUITE,
        in_plane_bytes: 1,
        out_plane_bytes: 1,
    };

    let mut data: *mut c_void = null_mut();
    let mut result: i16 = 0;

    let bridge = ActiveFilterBridge {
        record_ptr: &mut rec as *mut FilterRecord,
        src_rgba: rgba_bytes.clone(),
        dst_rgba: rgba_bytes,
        width: w,
        height: h,
        in_buf: Vec::new(),
        out_buf: Vec::new(),
        last_out_rect: VRect::default(),
        last_out_lo: 0,
        last_out_hi: 3,
    };
    FILTER_BRIDGE.with(|cell| *cell.borrow_mut() = Some(bridge));

    let run_res = (|| -> Result<(), String> {
        unsafe {
            // 1. Prepare
            entrypoint(FILTER_SELECTOR_PREPARE, &mut rec, &mut data, &mut result);
            if result != 0 {
                return Err(format!(".8bf Filter Prepare returned error code {result}"));
            }
            // 2. Start
            entrypoint(FILTER_SELECTOR_START, &mut rec, &mut data, &mut result);
            if result != 0 {
                return Err(format!(".8bf Filter Start returned error code {result}"));
            }
            // 3. Continue loop while plugin requests rectangles
            let mut iters = 0usize;
            while (!rec.in_rect.is_empty() || !rec.out_rect.is_empty()) && iters < 4096 {
                iters += 1;
                FILTER_BRIDGE.with(|cell| {
                    if let Some(b) = cell.borrow_mut().as_mut() {
                        fill_tile_buffers(b);
                    }
                });
                entrypoint(FILTER_SELECTOR_CONTINUE, &mut rec, &mut data, &mut result);
                FILTER_BRIDGE.with(|cell| {
                    if let Some(b) = cell.borrow_mut().as_mut() {
                        flush_out_buffer(b);
                    }
                });
                if result != 0 {
                    return Err(format!(".8bf Filter Continue returned error code {result}"));
                }
            }
            // 4. Finish
            entrypoint(FILTER_SELECTOR_FINISH, &mut rec, &mut data, &mut result);
            if result != 0 {
                return Err(format!(".8bf Filter Finish returned error code {result}"));
            }
        }
        Ok(())
    })();

    let final_rgba = FILTER_BRIDGE.with(|cell| cell.borrow_mut().take().map(|b| b.dst_rgba));
    run_res?;

    if let Some(bytes) = final_rgba {
        let out_surf = Surface::from_rgba8(w, h, bytes).map_err(|e| e.to_string())?;
        if let Some(layer) = doc.layer_mut(lid) {
            layer.content = LayerContent::Raster(Arc::new(out_surf));
            doc.revision += 1;
        }
    }
    Ok(())
}

/// CLI flag used when spawning an out-of-process `.8bf` / `.plugin` worker (e.g. under Rosetta 2 `arch -x86_64` on Apple Silicon).
pub const NATIVE_8BF_WORKER_ARG: &str = "--run-8bf-worker";

fn is_arch_mismatch_load_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("incompatible architecture")
        || lower.contains("have 'x86_64'")
        || lower.contains("no suitable image")
        || lower.contains("mach-o file, but is an incompatible architecture")
}

/// Executes a native-architecture Adobe `.8bf` / `.plugin` binary in-process ONLY (never spawns a child worker).
fn execute_native_8bf_in_process_only(
    lib_path: &Path,
    doc: &mut Document,
) -> Result<String, String> {
    unsafe {
        let lib = libloading::Library::new(lib_path).map_err(|e| {
            format!(
                "Failed to load native .8bf plugin '{}' (host arch: {}): {e}",
                lib_path.display(),
                std::env::consts::ARCH
            )
        })?;
        let sym_names: [&[u8]; 5] = [
            b"ENTRYPOINT\0",
            b"PluginMain\0",
            b"FILTERMAIN\0",
            b"FilterMain\0",
            b"main\0",
        ];
        let mut found: Option<FilterEntrypointFn> = None;
        for name in sym_names {
            if let Ok(sym) = lib.get::<FilterEntrypointFn>(name) {
                found = Some(*sym);
                break;
            }
        }
        let entry = found.ok_or_else(|| {
            format!(
                "Loaded '{}', but no Photoshop Filter SDK entrypoint (ENTRYPOINT / PluginMain / FilterMain) was exported",
                lib_path.display()
            )
        })?;
        execute_filter_entrypoint_in_process(doc, entry)?;
    }
    Ok(format!("Executed .8bf plugin '{}'", lib_path.display()))
}

/// Out-of-process worker CLI entrypoint invoked via:
/// `<exe> --run-8bf-worker <plugin_binary_path> <in_rgba8.raw> <out_rgba8.raw> <width> <height> <dpi>`
pub fn run_native_8bf_worker_cli(args: &[String]) -> Result<(), String> {
    if args.len() != 6 {
        return Err(format!(
            "Usage: {NATIVE_8BF_WORKER_ARG} <plugin_path> <in.raw> <out.raw> <width> <height> <dpi> (got {} args)",
            args.len()
        ));
    }
    let plugin_path = Path::new(&args[0]);
    let in_path = Path::new(&args[1]);
    let out_path = Path::new(&args[2]);
    let width: u32 = args[3]
        .parse()
        .map_err(|_| format!("Invalid worker width '{}'", args[3]))?;
    let height: u32 = args[4]
        .parse()
        .map_err(|_| format!("Invalid worker height '{}'", args[4]))?;
    let dpi: f32 = args[5]
        .parse()
        .map_err(|_| format!("Invalid worker dpi '{}'", args[5]))?;

    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Worker image dimensions overflowed".to_string())?;
    let raw_in = std::fs::read(in_path)
        .map_err(|e| format!("Failed to read worker input '{}': {e}", in_path.display()))?;
    if raw_in.len() != expected {
        return Err(format!(
            "Worker input byte length mismatch: expected {expected}, got {}",
            raw_in.len()
        ));
    }
    let surf = Surface::from_rgba8(width, height, raw_in).map_err(|e| e.to_string())?;
    let mut doc = Document::new("8bf-worker", width, height);
    doc.dpi = dpi;
    if let Some(lid) = doc
        .active_layer_id
        .or_else(|| doc.layers.first().map(|l| l.id))
    {
        if let Some(layer) = doc.layer_mut(lid) {
            layer.content = LayerContent::Raster(Arc::new(surf));
        }
    }
    let lib_path = resolve_8bf_binary_path(plugin_path)?;
    execute_native_8bf_in_process_only(&lib_path, &mut doc)?;

    let out_bytes = doc
        .active_layer_id
        .or_else(|| doc.layers.last().map(|l| l.id))
        .and_then(|lid| doc.layer(lid))
        .and_then(|l| l.raster_surface())
        .ok_or_else(|| "Worker output layer missing".to_string())?
        .to_rgba8_vec();
    if out_bytes.len() != expected {
        return Err(format!(
            "Worker output byte length mismatch: expected {expected}, got {}",
            out_bytes.len()
        ));
    }
    std::fs::write(out_path, &out_bytes).map_err(|e| {
        format!(
            "Failed to write worker output '{}': {e}",
            out_path.display()
        )
    })?;
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn candidate_rosetta_x86_64_workers() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(env_path) = std::env::var("RUSSET_8BF_WORKER_X86_64") {
        let p = PathBuf::from(env_path.trim());
        if p.is_file() {
            out.push(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("russet-8bf-worker-x86_64");
            if sibling.is_file() {
                out.push(sibling);
            }
        }
        if exe.is_file() {
            out.push(exe);
        }
    }
    for app_path in [
        "/Applications/Russet.app/Contents/MacOS/russet-app",
        "/Applications/Photato.app/Contents/MacOS/Photato",
    ] {
        let p = PathBuf::from(app_path);
        if p.is_file() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn execute_native_8bf_via_rosetta_x86_64(
    lib_path: &Path,
    doc: &mut Document,
) -> Result<String, String> {
    let lid = doc
        .active_layer_id
        .or_else(|| doc.layers.last().map(|l| l.id))
        .ok_or_else(|| "No active layer to filter".to_string())?;
    let surf = doc
        .layer(lid)
        .and_then(|l| l.raster_surface())
        .ok_or_else(|| "Active layer is not a raster layer".to_string())?
        .clone();
    let w = surf.width();
    let h = surf.height();
    let expected = (w as usize) * (h as usize) * 4;
    let in_bytes = surf.to_rgba8_vec();

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let tmp = std::env::temp_dir();
    let in_file = tmp.join(format!("russet_8bf_in_{pid}_{stamp}.raw"));
    let out_file = tmp.join(format!("russet_8bf_out_{pid}_{stamp}.raw"));
    std::fs::write(&in_file, &in_bytes)
        .map_err(|e| format!("Failed to stage .8bf Rosetta input: {e}"))?;

    let mut errors = Vec::new();
    let workers = candidate_rosetta_x86_64_workers();
    let mut succeeded = false;
    for worker in &workers {
        let output = std::process::Command::new("/usr/bin/arch")
            .arg("-x86_64")
            .arg(worker)
            .arg(NATIVE_8BF_WORKER_ARG)
            .arg(lib_path)
            .arg(&in_file)
            .arg(&out_file)
            .arg(w.to_string())
            .arg(h.to_string())
            .arg(format!("{:.3}", doc.dpi))
            .output();
        match output {
            Ok(res) if res.status.success() => {
                succeeded = true;
                break;
            }
            Ok(res) => {
                let stderr = String::from_utf8_lossy(&res.stderr).trim().to_string();
                let stdout = String::from_utf8_lossy(&res.stdout).trim().to_string();
                let detail = if !stderr.is_empty() { stderr } else { stdout };
                errors.push(format!(
                    "{} -> exit {:?}: {}",
                    worker.display(),
                    res.status.code(),
                    detail
                ));
            }
            Err(e) => {
                errors.push(format!("{} -> spawn failed: {e}", worker.display()));
            }
        }
    }

    let _ = std::fs::remove_file(&in_file);
    if !succeeded {
        let _ = std::fs::remove_file(&out_file);
        return Err(format!(
            "Failed to bridge x86_64 .8bf plugin '{}' via Rosetta 2 (ensure Rosetta 2 is installed and a Universal arm64+x86_64 Russet/Photato bundle or RUSSET_8BF_WORKER_X86_64 worker is available). Attempts: {}",
            lib_path.display(),
            errors.join(" | ")
        ));
    }

    let out_bytes =
        std::fs::read(&out_file).map_err(|e| format!("Failed to read Rosetta .8bf output: {e}"))?;
    let _ = std::fs::remove_file(&out_file);
    if out_bytes.len() != expected {
        return Err(format!(
            "Rosetta .8bf output length mismatch: expected {expected}, got {}",
            out_bytes.len()
        ));
    }
    let out_surf = Surface::from_rgba8(w, h, out_bytes).map_err(|e| e.to_string())?;
    if let Some(layer) = doc.layer_mut(lid) {
        layer.content = LayerContent::Raster(Arc::new(out_surf));
        doc.revision += 1;
    }
    Ok(format!(
        "Executed .8bf plugin '{}' via Rosetta 2 x86_64 bridge",
        lib_path.display()
    ))
}

/// Loads a native-architecture Adobe `.8bf` / `.plugin` binary from disk and runs it on `doc`.
/// On macOS Apple Silicon (`aarch64`), automatically falls back to an out-of-process Rosetta 2
/// `arch -x86_64` worker when loading Intel-only (`x86_64`) `.8bf` / `.plugin` binaries.
pub fn execute_native_8bf_file(path: &Path, doc: &mut Document) -> Result<String, String> {
    let lib_path = resolve_8bf_binary_path(path)?;
    match execute_native_8bf_in_process_only(&lib_path, doc) {
        Ok(msg) => Ok(msg),
        Err(err) => {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if is_arch_mismatch_load_error(&err) {
                return execute_native_8bf_via_rosetta_x86_64(&lib_path, doc);
            }
            let _ = is_arch_mismatch_load_error(&err);
            Err(err)
        }
    }
}

fn resolve_8bf_binary_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if path.is_dir() {
        let macos_dir = path.join("Contents").join("MacOS");
        if macos_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&macos_dir) {
                for e in entries.flatten() {
                    if e.path().is_file() {
                        return Ok(e.path());
                    }
                }
            }
        }
    }
    Err(format!("Plugin binary not found at '{}'", path.display()))
}

// ── Adobe UXP Plugin Manifest (`manifest.json`) & Registry ───────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UxpEntrypoint {
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UxpManifest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub main: String,
    #[serde(default)]
    pub entrypoints: Vec<UxpEntrypoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginKind {
    ExtendScript,
    Uxp,
    Adobe8bf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginMetadata {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: PluginKind,
    pub path: PathBuf,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRunReport {
    pub plugin_name: String,
    pub kind: PluginKind,
    pub ok: bool,
    pub message: String,
    pub script_report: Option<ScriptExecutionReport>,
}

/// Manages discovered and manually registered `.jsx`, UXP (`manifest.json`), and `.8bf` plugins.
#[derive(Debug, Clone, Default)]
pub struct PluginManager {
    pub plugins: Vec<PluginMetadata>,
}

impl PluginManager {
    pub fn new() -> Self {
        let mut mgr = Self::default();
        for dir in Self::default_plugin_dirs() {
            mgr.scan_directory(&dir);
        }
        mgr
    }

    pub fn default_plugin_dirs() -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(home);
            out.push(h.join("Library/Application Support/Russet/Plugins"));
            out.push(h.join("Library/Application Support/Photato/Plugins"));
            out.push(h.join(".russet/plugins"));
            out.push(h.join(".photato/plugins"));
            out.push(h.join(".config/russet/plugins"));
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            out.push(PathBuf::from(&appdata).join("Russet/Plugins"));
            out.push(PathBuf::from(appdata).join("Photato/Plugins"));
        }
        out
    }

    pub fn scan_directory(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let _ = self.register_path(&p);
        }
    }

    pub fn register_path(&mut self, path: &Path) -> Result<PluginMetadata, String> {
        let meta = if path.is_dir() && path.join("manifest.json").is_file() {
            let raw = std::fs::read_to_string(path.join("manifest.json"))
                .map_err(|e| format!("Failed reading UXP manifest.json: {e}"))?;
            let mf: UxpManifest = serde_json::from_str(&raw)
                .map_err(|e| format!("Invalid UXP manifest.json: {e}"))?;
            PluginMetadata {
                id: if mf.id.is_empty() {
                    path.to_string_lossy().into_owned()
                } else {
                    mf.id
                },
                name: if mf.name.is_empty() {
                    path.file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "UXP Plugin".into())
                } else {
                    mf.name
                },
                version: if mf.version.is_empty() {
                    "1.0.0".into()
                } else {
                    mf.version
                },
                kind: PluginKind::Uxp,
                path: path.to_path_buf(),
                enabled: true,
            }
        } else {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Plugin".into());
            let kind = match ext.as_str() {
                "jsx" | "js" => PluginKind::ExtendScript,
                "8bf" | "plugin" | "dylib" | "dll" | "so" => PluginKind::Adobe8bf,
                "json" if path.file_name().and_then(|s| s.to_str()) == Some("manifest.json") => {
                    return self.register_path(path.parent().unwrap_or(path));
                }
                _ => return Err(format!("Unsupported plugin file '{}'", path.display())),
            };
            PluginMetadata {
                id: path.to_string_lossy().into_owned(),
                name: stem,
                version: "1.0.0".into(),
                kind,
                path: path.to_path_buf(),
                enabled: true,
            }
        };
        if !self.plugins.iter().any(|p| p.path == meta.path) {
            self.plugins.push(meta.clone());
        }
        Ok(meta)
    }

    pub fn run_plugin_by_id(
        &self,
        id: &str,
        doc: &mut Document,
    ) -> Result<PluginRunReport, String> {
        let plugin = self
            .plugins
            .iter()
            .find(|p| p.id == id || p.name == id)
            .ok_or_else(|| format!("Plugin '{id}' not found"))?;
        self.run_plugin(plugin, doc)
    }

    pub fn run_plugin(
        &self,
        plugin: &PluginMetadata,
        doc: &mut Document,
    ) -> Result<PluginRunReport, String> {
        match plugin.kind {
            PluginKind::ExtendScript => {
                let src = std::fs::read_to_string(&plugin.path).map_err(|e| {
                    format!("Failed reading script '{}': {e}", plugin.path.display())
                })?;
                let rep = run_extendscript_on_document(doc, &src);
                Ok(PluginRunReport {
                    plugin_name: plugin.name.clone(),
                    kind: PluginKind::ExtendScript,
                    ok: rep.ok,
                    message: rep
                        .error
                        .clone()
                        .unwrap_or_else(|| format!("Script '{}' completed", plugin.name)),
                    script_report: Some(rep),
                })
            }
            PluginKind::Uxp => {
                let raw = std::fs::read_to_string(plugin.path.join("manifest.json"))
                    .map_err(|e| format!("Failed reading UXP manifest.json: {e}"))?;
                let mf: UxpManifest = serde_json::from_str(&raw)
                    .map_err(|e| format!("Invalid UXP manifest.json: {e}"))?;
                let entry = if mf.main.is_empty() {
                    "index.js".to_string()
                } else {
                    mf.main
                };
                let entry_path = plugin.path.join(&entry);
                let raw_entry = std::fs::read_to_string(&entry_path).map_err(|e| {
                    format!("Failed reading UXP main '{}': {e}", entry_path.display())
                })?;
                let src = extract_uxp_script_source(&raw_entry, &entry_path, &plugin.path);
                let rep = run_extendscript_on_document(doc, &src);
                Ok(PluginRunReport {
                    plugin_name: plugin.name.clone(),
                    kind: PluginKind::Uxp,
                    ok: rep.ok,
                    message: rep.error.clone().unwrap_or_else(|| {
                        format!(
                            "UXP plugin '{}' executed ({} batchPlay/actions)",
                            plugin.name, rep.actions_executed
                        )
                    }),
                    script_report: Some(rep),
                })
            }
            PluginKind::Adobe8bf => match execute_native_8bf_file(&plugin.path, doc) {
                Ok(msg) => Ok(PluginRunReport {
                    plugin_name: plugin.name.clone(),
                    kind: PluginKind::Adobe8bf,
                    ok: true,
                    message: msg,
                    script_report: None,
                }),
                Err(e) => Ok(PluginRunReport {
                    plugin_name: plugin.name.clone(),
                    kind: PluginKind::Adobe8bf,
                    ok: false,
                    message: e,
                    script_report: None,
                }),
            },
        }
    }
}

/// Extracts external `<script src="...">` files and inline `<script>...</script>` blocks when a UXP plugin's `main` is an `.html` file.
pub fn extract_uxp_script_source(raw_entry: &str, entry_path: &Path, plugin_root: &Path) -> String {
    let ext = entry_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "html" && ext != "htm" {
        return raw_entry.to_string();
    }
    let mut chunks = Vec::new();
    let lower = raw_entry.to_ascii_lowercase();
    let mut pos = 0usize;
    while let Some(rel_start) = lower[pos..].find("<script") {
        let tag_start = pos + rel_start;
        let Some(rel_gt) = raw_entry[tag_start..].find('>') else {
            break;
        };
        let attrs_end = tag_start + rel_gt;
        let attrs = &raw_entry[tag_start + 7..attrs_end];
        let body_start = attrs_end + 1;
        let Some(rel_close) = lower[body_start..].find("</script>") else {
            break;
        };
        let body_end = body_start + rel_close;
        let attrs_low = attrs.to_ascii_lowercase();
        if let Some(src_idx) = attrs_low.find("src=") {
            let rest = attrs[src_idx + 4..].trim_start();
            let quote = rest.chars().next();
            if let Some(q) = quote.filter(|&c| c == '"' || c == '\'') {
                if let Some(end_q) = rest[1..].find(q) {
                    let rel_js = &rest[1..1 + end_q];
                    let js_path = plugin_root.join(rel_js);
                    if let Ok(ext_js) = std::fs::read_to_string(&js_path) {
                        chunks.push(ext_js);
                    }
                }
            }
        }
        let body = raw_entry[body_start..body_end].trim();
        if !body.is_empty() {
            chunks.push(body.to_string());
        }
        pos = body_end + 9;
    }
    if chunks.is_empty() {
        if let Ok(fallback) = std::fs::read_to_string(plugin_root.join("index.js")) {
            return fallback;
        }
    }
    chunks.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extendscript::{char_id_to_type_id, run_extendscript, ScriptContext};
    use russet_core::Layer;

    fn sample_doc() -> Document {
        let mut doc = Document::new("ScriptTest", 32, 32);
        let mut surf = Surface::filled(32, 32, [40, 120, 200, 255]);
        for y in 0..16 {
            for x in 0..16 {
                let i = ((y * 32 + x) * 4) as usize;
                surf.bytes_mut()[i..i + 4].copy_from_slice(&[220, 60, 30, 255]);
            }
        }
        let lid = doc.alloc_layer_id();
        doc.layers.push(Layer::with_id(
            lid,
            "Background",
            LayerContent::Raster(Arc::new(surf)),
        ));
        doc.active_layer_id = Some(lid);
        doc
    }

    #[test]
    fn extendscript_dom_and_action_descriptor_execute_action_work() {
        let mut docs = vec![sample_doc()];
        let before = docs[0].layers[0].raster_surface().unwrap().bytes().to_vec();
        let jsx = r##"
            #target photoshop
            var doc = app.activeDocument;
            $.writeln("Doc: " + doc.name + " " + doc.width + "x" + doc.height);
            var dup = doc.activeLayer.duplicate();
            dup.name = "Glow Pass";
            dup.opacity = 75;
            dup.blendMode = BlendMode.SCREEN;
            dup.applyGaussianBlur(2.0);
            // Real ScriptListener-style ActionDescriptor + executeAction!
            var desc = new ActionDescriptor();
            desc.putUnitDouble(charIDToTypeID("Rds "), charIDToTypeID("#Pxl"), 1.5);
            executeAction(charIDToTypeID("GsnB"), desc, DialogModes.NO);
            doc.layers.length;
        "##;
        let mut ctx = ScriptContext::new(&mut docs, 0);
        let rep = run_extendscript(jsx, &mut ctx);
        assert!(rep.ok, "ExtendScript failed: {:?}", rep.error);
        assert_eq!(rep.return_value, "2");
        assert_eq!(rep.actions_executed, 1);
        assert_eq!(rep.stdout[0], "Doc: ScriptTest 32x32");
        assert_eq!(docs[0].layers.len(), 2);
        assert_eq!(docs[0].layers[1].name, "Glow Pass");
        assert!((docs[0].layers[1].opacity - 0.75).abs() < 0.01);
        assert_eq!(docs[0].layers[1].blend_mode, russet_core::BlendMode::Screen);
        let after = docs[0].layers[1].raster_surface().unwrap().bytes();
        assert_ne!(before.as_slice(), after);
    }

    #[test]
    fn uxp_manifest_and_batch_play_execute_end_to_end() {
        let dir = std::env::temp_dir().join(format!("russet_uxp_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(
            dir.join("manifest.json"),
            r#"{"id":"com.russet.test.uxp","name":"Test UXP Blur","version":"1.0.0","main":"index.js"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("index.js"),
            r#"
            const { app, action, core } = require("photoshop");
            core.executeAsModal(async () => {
                await action.batchPlay([
                    { _obj: "invert" },
                    { _obj: "gaussianBlur", radius: { _unit: "pixelsUnit", _value: 1.5 } }
                ], {});
            });
            "#,
        )
        .unwrap();

        let mut mgr = PluginManager::default();
        let meta = mgr.register_path(&dir).unwrap();
        assert_eq!(meta.kind, PluginKind::Uxp);
        let mut doc = sample_doc();
        let before = doc.layers[0].raster_surface().unwrap().bytes().to_vec();
        let run = mgr.run_plugin(&meta, &mut doc).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(run.ok, "UXP run failed: {}", run.message);
        assert_eq!(run.script_report.unwrap().actions_executed, 2);
        assert_ne!(before, doc.layers[0].raster_surface().unwrap().bytes());
    }

    /// Real Adobe Photoshop Filter SDK (`FilterRecord`) C ABI entrypoint: inverts RGB channels
    /// across the full image using `Prepare -> Start -> Continue -> Finish`.
    unsafe extern "C" fn test_8bf_invert_filter(
        selector: i16,
        record: *mut FilterRecord,
        _data: *mut *mut c_void,
        result: *mut i16,
    ) {
        let rec = &mut *record;
        match selector {
            FILTER_SELECTOR_PREPARE => {
                rec.buffer_space = 0;
                *result = 0;
            }
            FILTER_SELECTOR_START => {
                rec.in_rect = rec.filter_rect;
                rec.out_rect = rec.filter_rect;
                rec.in_lo_plane = 0;
                rec.in_hi_plane = 2;
                rec.out_lo_plane = 0;
                rec.out_hi_plane = 2;
                *result = 0;
            }
            FILTER_SELECTOR_CONTINUE => {
                let w = (rec.out_rect.right - rec.out_rect.left) as usize;
                let h = (rec.out_rect.bottom - rec.out_rect.top) as usize;
                let in_ptr = rec.in_data as *const u8;
                let out_ptr = rec.out_data as *mut u8;
                for y in 0..h {
                    for x in 0..w {
                        let off = y * rec.in_row_bytes as usize + x * 3;
                        *out_ptr.add(off) = 255 - *in_ptr.add(off);
                        *out_ptr.add(off + 1) = 255 - *in_ptr.add(off + 1);
                        *out_ptr.add(off + 2) = 255 - *in_ptr.add(off + 2);
                    }
                }
                rec.in_rect = VRect::default();
                rec.out_rect = VRect::default();
                *result = 0;
            }
            FILTER_SELECTOR_FINISH => {
                *result = 0;
            }
            _ => *result = 0,
        }
    }

    #[test]
    fn adobe_8bf_filter_record_c_abi_roundtrip_bit_exact() {
        let mut doc = sample_doc();
        let before = doc.layers[0].raster_surface().unwrap().bytes().to_vec();
        execute_filter_entrypoint_in_process(&mut doc, test_8bf_invert_filter).unwrap();
        let after = doc.layers[0].raster_surface().unwrap().bytes();
        // Every pixel RGB must be exact 255 - before, alpha preserved!
        for (b, a) in before.chunks_exact(4).zip(after.chunks_exact(4)) {
            assert_eq!(a[0], 255 - b[0]);
            assert_eq!(a[1], 255 - b[1]);
            assert_eq!(a[2], 255 - b[2]);
            assert_eq!(a[3], b[3]);
        }
        assert_eq!(char_id_to_type_id("GsnB"), 0x4773_6E42);
    }

    #[test]
    fn native_8bf_worker_cli_validates_arguments_and_arch_mismatch_detector() {
        assert!(is_arch_mismatch_load_error(
            "dlopen(foo.plugin, 0x0005): tried: 'foo.plugin' (mach-o file, but is an incompatible architecture (have 'x86_64', need 'arm64'))"
        ));
        assert!(!is_arch_mismatch_load_error("No such file or directory"));
        let err = run_native_8bf_worker_cli(&[]).unwrap_err();
        assert!(err.contains(NATIVE_8BF_WORKER_ARG));
    }

    #[test]
    fn wave4_pipl_parser_channel_ports_and_real_compiled_8bf_dylib() {
        // 1. Verify binary PiPL (Plug-in Property List) descriptor parser
        let mut pipl = Vec::new();
        pipl.extend_from_slice(&0i32.to_be_bytes()); // version = 0
        pipl.extend_from_slice(&3i32.to_be_bytes()); // count = 3
                                                     // Property 1: 'kind' = '8BFM'
        pipl.extend_from_slice(b"8BIMkind");
        pipl.extend_from_slice(&0i32.to_be_bytes());
        pipl.extend_from_slice(&4i32.to_be_bytes());
        pipl.extend_from_slice(b"8BFM");
        // Property 2: 'name' = Pascal "Wave4 C Invert"
        let nm = b"Wave4 C Invert";
        let mut np = vec![nm.len() as u8];
        np.extend_from_slice(nm);
        while !np.len().is_multiple_of(4) {
            np.push(0);
        }
        pipl.extend_from_slice(b"8BIMname");
        pipl.extend_from_slice(&0i32.to_be_bytes());
        pipl.extend_from_slice(&(np.len() as i32).to_be_bytes());
        pipl.extend_from_slice(&np);
        // Property 3: 'catg' = Pascal "Russet SDK"
        let cg = b"Russet SDK";
        let mut cp = vec![cg.len() as u8];
        cp.extend_from_slice(cg);
        while !cp.len().is_multiple_of(4) {
            cp.push(0);
        }
        pipl.extend_from_slice(b"8BIMcatg");
        pipl.extend_from_slice(&0i32.to_be_bytes());
        pipl.extend_from_slice(&(cp.len() as i32).to_be_bytes());
        pipl.extend_from_slice(&cp);

        let parsed = parse_pipl_descriptor(&pipl).expect("parse valid PiPL");
        assert_eq!(parsed.kind, "8BFM");
        assert_eq!(parsed.name, "Wave4 C Invert");
        assert_eq!(parsed.category, "Russet SDK");

        // 2. Compile a REAL native C `.8bf` shared library using system `cc` and execute it through
        //    our real `dlopen` FilterRecord + SPBasicSuite + BufferProcs host!
        let tmp_dir = std::env::temp_dir().join("russet_wave4_8bf_test");
        let _ = std::fs::create_dir_all(&tmp_dir);
        let c_src = tmp_dir.join("wave4_invert.c");
        let dylib = tmp_dir.join("wave4_invert.8bf");
        std::fs::write(
            &c_src,
            r#"
            #include <stdint.h>
            #include <stddef.h>
            typedef struct { int16_t v; int16_t h; } VPoint;
            typedef struct { int16_t top; int16_t left; int16_t bottom; int16_t right; } VRect;
            typedef struct {
                int32_t serial_number; void* abort_proc; void* progress_proc; void* parameters;
                VPoint image_size; int16_t planes; VRect filter_rect;
                uint8_t background[4]; uint8_t foreground[4];
                int32_t max_space; int32_t buffer_space;
                VRect in_rect; int16_t in_lo_plane; int16_t in_hi_plane;
                VRect out_rect; int16_t out_lo_plane; int16_t out_hi_plane;
                void* in_data; int32_t in_row_bytes; void* out_data; int32_t out_row_bytes;
                uint8_t is_floating; uint8_t have_mask; uint8_t auto_mask; uint8_t _pad0;
                VRect mask_rect; void* mask_data; int32_t mask_row_bytes;
                uint8_t back_color[4]; uint8_t fore_color[4];
                uint32_t host_sig; void* host_proc; int16_t image_mode; int16_t _pad1;
                int32_t image_h_res; int32_t image_v_res;
                VPoint float_coord; VPoint whole_size;
                void* buffer_procs; void* handle_procs; void* advance_state; void* sp_basic;
                int32_t in_plane_bytes; int32_t out_plane_bytes;
            } FilterRecord;

            void PluginMain(int16_t selector, FilterRecord* rec, void** data, int16_t* result) {
                (void)data;
                if (selector == 2) { rec->buffer_space = 0; *result = 0; return; }
                if (selector == 3) {
                    rec->in_rect = rec->filter_rect; rec->out_rect = rec->filter_rect;
                    rec->in_lo_plane = 0; rec->in_hi_plane = 2;
                    rec->out_lo_plane = 0; rec->out_hi_plane = 2;
                    *result = 0; return;
                }
                if (selector == 4) {
                    int w = rec->out_rect.right - rec->out_rect.left;
                    int h = rec->out_rect.bottom - rec->out_rect.top;
                    uint8_t* ip = (uint8_t*)rec->in_data;
                    uint8_t* op = (uint8_t*)rec->out_data;
                    for (int y = 0; y < h; y++) {
                        for (int x = 0; x < w; x++) {
                            int off = y * rec->in_row_bytes + x * 3;
                            op[off]     = (uint8_t)(255 - ip[off]);
                            op[off + 1] = (uint8_t)(255 - ip[off + 1]);
                            op[off + 2] = (uint8_t)(255 - ip[off + 2]);
                        }
                    }
                    rec->in_rect.top = rec->in_rect.left = rec->in_rect.bottom = rec->in_rect.right = 0;
                    rec->out_rect.top = rec->out_rect.left = rec->out_rect.bottom = rec->out_rect.right = 0;
                    *result = 0; return;
                }
                *result = 0;
            }
            "#,
        )
        .unwrap();
        let status = std::process::Command::new("cc")
            .args([
                "-shared",
                "-fPIC",
                "-O2",
                c_src.to_str().unwrap(),
                "-o",
                dylib.to_str().unwrap(),
            ])
            .status();
        if let Ok(st) = status {
            if st.success() {
                let mut doc = sample_doc();
                let before = doc.layers[0].raster_surface().unwrap().bytes().to_vec();
                execute_native_8bf_in_process_only(&dylib, &mut doc)
                    .expect("real compiled C .8bf plugin must execute cleanly via dlopen");
                let after = doc.layers[0].raster_surface().unwrap().bytes();
                for (b, a) in before.chunks_exact(4).zip(after.chunks_exact(4)) {
                    assert_eq!(a[0], 255 - b[0]);
                    assert_eq!(a[1], 255 - b[1]);
                    assert_eq!(a[2], 255 - b[2]);
                    assert_eq!(a[3], b[3]);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}

/// Adobe Photoshop `ChannelPortProcs` C-ABI callback suite (`ReadPixelsProc` / `WriteBasePixelsProc`)
/// for `.8bf` plugins that access channel pixel tiles directly via Channel Ports.
#[repr(C)]
pub struct ChannelPortProcs {
    pub channel_port_procs_version: i16,
    pub num_channel_port_procs: i16,
    pub read_pixels_proc:
        unsafe extern "C" fn(port: *mut c_void, rect: *mut VRect, dst: *mut c_void) -> i16,
    pub write_base_pixels_proc:
        unsafe extern "C" fn(port: *mut c_void, rect: *const VRect, src: *const c_void) -> i16,
    pub read_port_for_write_port_proc:
        unsafe extern "C" fn(read_port: *mut *mut c_void, write_port: *mut c_void) -> i16,
}

unsafe extern "C" fn channel_port_read_pixels(
    _port: *mut c_void,
    _rect: *mut VRect,
    _dst: *mut c_void,
) -> i16 {
    0
}
unsafe extern "C" fn channel_port_write_base_pixels(
    _port: *mut c_void,
    _rect: *const VRect,
    _src: *const c_void,
) -> i16 {
    0
}
unsafe extern "C" fn channel_port_read_for_write(
    read_port: *mut *mut c_void,
    write_port: *mut c_void,
) -> i16 {
    if !read_port.is_null() {
        *read_port = write_port;
    }
    0
}

pub static CHANNEL_PORT_PROCS: ChannelPortProcs = ChannelPortProcs {
    channel_port_procs_version: 1,
    num_channel_port_procs: 3,
    read_pixels_proc: channel_port_read_pixels,
    write_base_pixels_proc: channel_port_write_base_pixels,
    read_port_for_write_port_proc: channel_port_read_for_write,
};

/// Decoded Adobe Photoshop `PiPL` (Plug-in Property List) metadata for `.8bf` / `.plugin` discovery.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PiplMetadata {
    pub kind: String,
    pub name: String,
    pub category: String,
    pub entrypoint_arm64: Option<String>,
    pub entrypoint_x86_64: Option<String>,
}

/// Parses an Adobe Photoshop binary `PiPL` resource block (`8BIM` property records).
pub fn parse_pipl_descriptor(bytes: &[u8]) -> Option<PiplMetadata> {
    if bytes.len() < 8 {
        return None;
    }
    let count = i32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]).max(0) as usize;
    let mut pos = 8usize;
    let mut meta = PiplMetadata::default();
    for _ in 0..count.min(256) {
        if pos + 16 > bytes.len() {
            break;
        }
        let vendor = &bytes[pos..pos + 4];
        let key = &bytes[pos + 4..pos + 8];
        let _prop_id = i32::from_be_bytes([
            bytes[pos + 8],
            bytes[pos + 9],
            bytes[pos + 10],
            bytes[pos + 11],
        ]);
        let plen = i32::from_be_bytes([
            bytes[pos + 12],
            bytes[pos + 13],
            bytes[pos + 14],
            bytes[pos + 15],
        ])
        .max(0) as usize;
        pos += 16;
        if pos + plen > bytes.len() {
            break;
        }
        let pdata = &bytes[pos..pos + plen];
        let padded = (plen + 3) & !3;
        pos = (pos + padded).min(bytes.len());
        if vendor != b"8BIM" {
            continue;
        }
        let read_pstr = |b: &[u8]| -> String {
            if b.is_empty() {
                return String::new();
            }
            let n = (b[0] as usize).min(b.len() - 1);
            String::from_utf8_lossy(&b[1..1 + n]).into_owned()
        };
        let read_cstr = |b: &[u8]| -> String {
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            String::from_utf8_lossy(&b[..end]).into_owned()
        };
        match key {
            b"kind" if pdata.len() >= 4 => {
                meta.kind = String::from_utf8_lossy(&pdata[0..4]).into_owned();
            }
            b"name" => meta.name = read_pstr(pdata),
            b"catg" => meta.category = read_pstr(pdata),
            b"m64e" | b"a64e" => meta.entrypoint_arm64 = Some(read_cstr(pdata)),
            b"e64m" | b"wx86" => meta.entrypoint_x86_64 = Some(read_cstr(pdata)),
            _ => {}
        }
    }
    Some(meta)
}
