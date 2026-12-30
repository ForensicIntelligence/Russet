//! Pure-Rust Photoshop ExtendScript (`.jsx`) & UXP JavaScript runtime.
//!
//! Supports standard ExtendScript / ES5 syntax (`#target photoshop`, `var`/`let`/`const`,
//! functions, closures, objects, arrays, loops, `if`/`else`, `try`/`catch`, `new`, `Math`,
//! `JSON`, `$.writeln`, `alert`) PLUS the Photoshop Scripting DOM (`app`, `documents`,
//! `activeDocument`, `artLayers`, `activeLayer`, `selection`, `SolidColor`, `ActionDescriptor`,
//! `ActionReference`, `ActionList`, `charIDToTypeID`, `stringIDToTypeID`, `executeAction`)
//! AND UXP `require("photoshop")` (`action.batchPlay`, `core.executeAsModal`), wired directly
//! into Russet's Photoshop 27.2.0-calibrated imaging & ATN engines.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use russet_core::{
    AtnAction, AtnStep, BlendMode, Document, Layer, LayerContent, LayerId, PixelDepth,
    PsDescriptor, PsReference, PsValue, SelectionMask, Surface,
};
use russet_gpu::GpuBatchOp;
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::atn_geometry::{
    expand_selection, rasterize_single_layer, resize_canvas, selection_bounds,
};
use russet_imaging::{
    average_filter, brightness_contrast, brightness_contrast_lut_rgb8, composite_document,
    desaturate, dust_and_scratches, emboss, feather_mask, gaussian_blur, high_pass, hue_saturation,
    invert_rgba8, levels, levels_luts_rgb8, map_ps_blend_mode, median, motion_blur,
    play_atn_action, resize, sharpen_3x3, sharpen_more_3x3, unsharp_mask, HueSaturationParams,
    LevelsChannel, LevelsParams, ResamplingMethod,
};
use serde::{Deserialize, Serialize};

/// Declarative ScriptUI widget node serialized from `new Window("dialog", ...)` for native rendering.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptUiWidget {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub value: f64,
    pub bool_value: bool,
    pub min_value: f64,
    pub max_value: f64,
    pub items: Vec<String>,
    pub selected_index: usize,
    pub children: Vec<ScriptUiWidget>,
}

/// Values returned from a live native ScriptUI modal dialog back into ExtendScript.
#[derive(Debug, Clone, Default)]
pub struct ScriptUiResult {
    /// `1` = OK, `2` = Cancel
    pub code: i32,
    pub text_values: HashMap<String, String>,
    pub num_values: HashMap<String, f64>,
    pub bool_values: HashMap<String, bool>,
    pub selection_indices: HashMap<String, usize>,
}

/// Optional native OS desktop UI bridge (`NSAlert`, `NSOpenPanel`, `NSSavePanel`, live `ScriptUI`).
/// Headless tests leave `ScriptContext::host = None` so scripts never block on modal dialogs.
pub trait ScriptHostCallbacks: Send + Sync {
    fn on_alert(&self, _msg: &str) {}
    fn on_confirm(&self, _msg: &str) -> bool {
        true
    }
    fn on_prompt(&self, _msg: &str, default_val: &str) -> Option<String> {
        Some(default_val.to_string())
    }
    fn on_open_file_dialog(&self, _prompt: &str, _multi: bool) -> Option<Vec<String>> {
        None
    }
    fn on_save_file_dialog(&self, _prompt: &str) -> Option<String> {
        None
    }
    fn on_select_folder_dialog(&self, _prompt: &str) -> Option<String> {
        None
    }
    fn on_show_script_ui(&self, _title: &str, _widgets: &[ScriptUiWidget]) -> ScriptUiResult {
        ScriptUiResult {
            code: 1,
            ..Default::default()
        }
    }
}

/// Mutable host context shared with an ExtendScript / UXP execution session.
pub struct ScriptContext<'a> {
    pub documents: &'a mut Vec<Document>,
    pub active_doc_idx: usize,
    pub fg_rgb: [u8; 3],
    pub bg_rgb: [u8; 3],
    pub stdout: Vec<String>,
    pub alerts: Vec<String>,
    pub actions_executed: usize,
    pub string_ids: HashMap<i64, String>,
    pub reverse_string_ids: HashMap<String, i64>,
    pub next_string_id: i64,
    pub script_path: Option<PathBuf>,
    pub host: Option<Arc<dyn ScriptHostCallbacks>>,
    pub engine: Option<Arc<ComputeEngine>>,
}

impl<'a> ScriptContext<'a> {
    pub fn new(documents: &'a mut Vec<Document>, active_doc_idx: usize) -> Self {
        Self {
            documents,
            active_doc_idx,
            fg_rgb: [0, 0, 0],
            bg_rgb: [255, 255, 255],
            stdout: Vec::new(),
            alerts: Vec::new(),
            actions_executed: 0,
            string_ids: HashMap::new(),
            reverse_string_ids: HashMap::new(),
            next_string_id: 0x0100_0000,
            script_path: None,
            host: None,
            engine: None,
        }
    }

    pub fn active_doc_mut(&mut self) -> Option<&mut Document> {
        if self.documents.is_empty() {
            return None;
        }
        let idx = self.active_doc_idx.min(self.documents.len() - 1);
        self.documents.get_mut(idx)
    }

    pub fn active_doc(&self) -> Option<&Document> {
        if self.documents.is_empty() {
            return None;
        }
        let idx = self.active_doc_idx.min(self.documents.len() - 1);
        self.documents.get(idx)
    }

    fn intern_string_id(&mut self, s: &str) -> i64 {
        if s.len() == 4 && s.is_ascii() {
            return char_id_to_type_id(s);
        }
        if let Some(&id) = self.reverse_string_ids.get(s) {
            return id;
        }
        let id = self.next_string_id;
        self.next_string_id += 1;
        self.reverse_string_ids.insert(s.to_string(), id);
        self.string_ids.insert(id, s.to_string());
        id
    }

    fn resolve_type_id(&self, id: i64) -> String {
        if let Some(s) = self.string_ids.get(&id) {
            return s.clone();
        }
        type_id_to_char_id(id)
    }
}

/// Result returned from running an ExtendScript (`.jsx`) or UXP script.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptExecutionReport {
    pub ok: bool,
    pub return_value: String,
    pub stdout: Vec<String>,
    pub alerts: Vec<String>,
    pub actions_executed: usize,
    pub error: Option<String>,
}

/// Converts a 4-character Adobe Photoshop CharID (e.g. `"GsnB"`) into its 32-bit big-endian TypeID.
pub fn char_id_to_type_id(s: &str) -> i64 {
    let b = s.as_bytes();
    let mut bytes = [b' '; 4];
    for (i, &ch) in b.iter().take(4).enumerate() {
        bytes[i] = ch;
    }
    u32::from_be_bytes(bytes) as i64
}

/// Converts a 32-bit TypeID back into its 4-character CharID string.
pub fn type_id_to_char_id(id: i64) -> String {
    let bytes = (id as u32).to_be_bytes();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Deterministic FNV-1a style hash for standalone `stringIDToTypeID` when no session table is used.
pub fn string_id_to_type_id(s: &str) -> i64 {
    if s.len() == 4 && s.is_ascii() {
        return char_id_to_type_id(s);
    }
    let mut h: u32 = 0x811c_9dc5;
    for &b in s.as_bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    (0x0100_0000 | (h & 0x00FF_FFFF)) as i64
}

pub fn type_id_to_string_id(id: i64) -> String {
    type_id_to_char_id(id)
}

/// Convenience helper: runs an ExtendScript `.jsx` source string directly against a single mutable `Document`.
pub fn run_extendscript_on_document(doc: &mut Document, source: &str) -> ScriptExecutionReport {
    let mut docs = vec![doc.clone()];
    let mut ctx = ScriptContext::new(&mut docs, 0);
    let report = run_extendscript(source, &mut ctx);
    if !docs.is_empty() {
        *doc = docs.remove(0);
    }
    report
}

/// Recursively expands ExtendScript `#include`, `//@include`, and `#includepath` directives
/// with cycle protection, matching Adobe Photoshop ExtendScript preprocessor semantics.
pub fn preprocess_includes(source: &str, base_dir: Option<&Path>) -> Result<String, String> {
    let mut visited = HashSet::new();
    let mut extra_dirs = Vec::new();
    preprocess_includes_inner(source, base_dir, &mut extra_dirs, &mut visited)
}

fn resolve_script_path(
    raw: &str,
    base_dir: Option<&Path>,
    extra_dirs: &[PathBuf],
) -> Option<PathBuf> {
    let expanded = expand_tilde_path(raw);
    let p = PathBuf::from(&expanded);
    if p.is_absolute() && p.exists() {
        return Some(p);
    }
    if let Some(dir) = base_dir {
        let cand = dir.join(&expanded);
        if cand.exists() {
            return Some(cand);
        }
    }
    for dir in extra_dirs {
        let cand = dir.join(&expanded);
        if cand.exists() {
            return Some(cand);
        }
    }
    if p.exists() {
        return Some(p);
    }
    None
}

fn expand_tilde_path(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home)
                .join(rest)
                .to_string_lossy()
                .into_owned();
        }
    }
    raw.to_string()
}

fn preprocess_includes_inner(
    source: &str,
    base_dir: Option<&Path>,
    extra_dirs: &mut Vec<PathBuf>,
    visited: &mut HashSet<PathBuf>,
) -> Result<String, String> {
    let mut out = String::with_capacity(source.len());
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("#includepath")
            .or_else(|| trimmed.strip_prefix("//@includepath"))
        {
            let cleaned = rest
                .trim()
                .trim_matches(|c| c == '"' || c == '\'' || c == ';');
            for part in cleaned.split(';') {
                let p = part.trim();
                if !p.is_empty() {
                    let exp = expand_tilde_path(p);
                    let pb = PathBuf::from(&exp);
                    if pb.is_absolute() {
                        extra_dirs.push(pb);
                    } else if let Some(base) = base_dir {
                        extra_dirs.push(base.join(pb));
                    } else {
                        extra_dirs.push(pb);
                    }
                }
            }
            out.push('\n');
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("#include")
            .or_else(|| trimmed.strip_prefix("//@include"))
        {
            let cleaned = rest
                .trim()
                .trim_matches(|c| c == '"' || c == '\'' || c == ';');
            let Some(resolved) = resolve_script_path(cleaned, base_dir, extra_dirs) else {
                return Err(format!("ExtendScript #include file not found: {cleaned}"));
            };
            let canon = resolved.canonicalize().unwrap_or(resolved.clone());
            if visited.insert(canon.clone()) {
                let content = std::fs::read_to_string(&resolved)
                    .map_err(|e| format!("ExtendScript #include read error ({cleaned}): {e}"))?;
                let expanded =
                    preprocess_includes_inner(&content, resolved.parent(), extra_dirs, visited)?;
                out.push_str(&expanded);
            }
            out.push('\n');
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

fn glob_matches(name: &str, pattern: &str) -> bool {
    if pattern.is_empty() || pattern == "*" || pattern == "*.*" {
        return true;
    }
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let s: Vec<char> = name.to_ascii_lowercase().chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let (mut star_p, mut star_s) = (None, 0usize);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_s = si;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_s += 1;
            si = star_s;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Runs an ExtendScript (`.jsx`) or UXP script against a live multi-document `ScriptContext`.
pub fn run_extendscript(source: &str, ctx: &mut ScriptContext<'_>) -> ScriptExecutionReport {
    let base_dir = ctx.script_path.as_deref().and_then(|p| p.parent());
    let expanded = match preprocess_includes(source, base_dir) {
        Ok(s) => s,
        Err(e) => {
            return ScriptExecutionReport {
                ok: false,
                return_value: String::new(),
                stdout: ctx.stdout.clone(),
                alerts: ctx.alerts.clone(),
                actions_executed: ctx.actions_executed,
                error: Some(e),
            };
        }
    };
    let tokens = match tokenize(&expanded) {
        Ok(t) => t,
        Err(e) => {
            return ScriptExecutionReport {
                ok: false,
                return_value: String::new(),
                stdout: ctx.stdout.clone(),
                alerts: ctx.alerts.clone(),
                actions_executed: ctx.actions_executed,
                error: Some(e),
            };
        }
    };
    let mut parser = Parser::new(tokens);
    let stmts = match parser.parse_program() {
        Ok(s) => s,
        Err(e) => {
            return ScriptExecutionReport {
                ok: false,
                return_value: String::new(),
                stdout: ctx.stdout.clone(),
                alerts: ctx.alerts.clone(),
                actions_executed: ctx.actions_executed,
                error: Some(e),
            };
        }
    };
    let mut interp = Interpreter::new();
    let eval_res = interp.eval_program(&stmts, ctx);
    interp.flush_gpu_batch(ctx, true);
    match eval_res {
        Ok(val) => ScriptExecutionReport {
            ok: true,
            return_value: val.to_display_string(),
            stdout: ctx.stdout.clone(),
            alerts: ctx.alerts.clone(),
            actions_executed: ctx.actions_executed,
            error: None,
        },
        Err(e) => ScriptExecutionReport {
            ok: false,
            return_value: String::new(),
            stdout: ctx.stdout.clone(),
            alerts: ctx.alerts.clone(),
            actions_executed: ctx.actions_executed,
            error: Some(e),
        },
    }
}

// ── Lexer ────────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Number(f64),
    Str(String),
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semi,
    Comma,
    Dot,
    Colon,
    Question,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    PlusPlus,
    MinusMinus,
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    EqEq,
    EqEqEq,
    BangEq,
    BangEqEq,
    Lt,
    Le,
    Gt,
    Ge,
    Bang,
    AndAnd,
    OrOr,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Arrow,
    Eof,
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut out = Vec::new();

    while i < n {
        let c = bytes[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // ExtendScript `#target photoshop` / `#include` directives
        if c == b'#' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Single-line comment
        if c == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment
        if c == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(n);
            continue;
        }
        // String literal
        if c == b'"' || c == b'\'' || c == b'`' {
            let quote = c;
            i += 1;
            let mut s = String::new();
            while i < n && bytes[i] != quote {
                if bytes[i] == b'\\' && i + 1 < n {
                    i += 1;
                    match bytes[i] {
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'\\' => s.push('\\'),
                        b'"' => s.push('"'),
                        b'\'' => s.push('\''),
                        b'x' if i + 2 < n => {
                            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                                if let Ok(code) = u8::from_str_radix(hex_str, 16) {
                                    s.push(code as char);
                                    i += 2;
                                } else {
                                    s.push('x');
                                }
                            }
                        }
                        b'u' if i + 4 < n => {
                            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 5]) {
                                if let Ok(code) = u32::from_str_radix(hex_str, 16) {
                                    if let Some(ch) = char::from_u32(code) {
                                        s.push(ch);
                                        i += 4;
                                    }
                                }
                            }
                        }
                        other => s.push(other as char),
                    }
                    i += 1;
                } else {
                    let ch = src[i..].chars().next().unwrap();
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            if i < n {
                i += 1;
            }
            out.push(Tok::Str(s));
            continue;
        }
        // Number literal
        if c.is_ascii_digit() || (c == b'.' && i + 1 < n && bytes[i + 1].is_ascii_digit()) {
            let start = i;
            if c == b'0' && i + 1 < n && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X') {
                i += 2;
                while i < n && bytes[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let v = i64::from_str_radix(&src[start + 2..i], 16)
                    .map_err(|e| format!("Invalid hex literal: {e}"))?;
                out.push(Tok::Number(v as f64));
                continue;
            }
            while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i < n && (bytes[i] == b'e' || bytes[i] == b'E') {
                i += 1;
                if i < n && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
                while i < n && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let v: f64 = src[start..i]
                .parse()
                .map_err(|e| format!("Invalid number '{}': {e}", &src[start..i]))?;
            out.push(Tok::Number(v));
            continue;
        }
        // Identifier / keyword
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            let start = i;
            while i < n
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            out.push(Tok::Ident(src[start..i].to_string()));
            continue;
        }
        // Multi-char operators
        let rem = &src[i..];
        let matched = if rem.starts_with("===") {
            Some((Tok::EqEqEq, 3))
        } else if rem.starts_with("!==") {
            Some((Tok::BangEqEq, 3))
        } else if rem.starts_with("==") {
            Some((Tok::EqEq, 2))
        } else if rem.starts_with("!=") {
            Some((Tok::BangEq, 2))
        } else if rem.starts_with("<=") {
            Some((Tok::Le, 2))
        } else if rem.starts_with(">=") {
            Some((Tok::Ge, 2))
        } else if rem.starts_with("&&") {
            Some((Tok::AndAnd, 2))
        } else if rem.starts_with("||") {
            Some((Tok::OrOr, 2))
        } else if rem.starts_with("++") {
            Some((Tok::PlusPlus, 2))
        } else if rem.starts_with("--") {
            Some((Tok::MinusMinus, 2))
        } else if rem.starts_with("+=") {
            Some((Tok::PlusEq, 2))
        } else if rem.starts_with("-=") {
            Some((Tok::MinusEq, 2))
        } else if rem.starts_with("*=") {
            Some((Tok::StarEq, 2))
        } else if rem.starts_with("/=") {
            Some((Tok::SlashEq, 2))
        } else if rem.starts_with("<<") {
            Some((Tok::Shl, 2))
        } else if rem.starts_with(">>") {
            Some((Tok::Shr, 2))
        } else if rem.starts_with("=>") {
            Some((Tok::Arrow, 2))
        } else {
            None
        };
        if let Some((tok, len)) = matched {
            out.push(tok);
            i += len;
            continue;
        }
        let single = match c {
            b'(' => Tok::LParen,
            b')' => Tok::RParen,
            b'{' => Tok::LBrace,
            b'}' => Tok::RBrace,
            b'[' => Tok::LBracket,
            b']' => Tok::RBracket,
            b';' => Tok::Semi,
            b',' => Tok::Comma,
            b'.' => Tok::Dot,
            b':' => Tok::Colon,
            b'?' => Tok::Question,
            b'+' => Tok::Plus,
            b'-' => Tok::Minus,
            b'*' => Tok::Star,
            b'/' => Tok::Slash,
            b'%' => Tok::Percent,
            b'=' => Tok::Eq,
            b'<' => Tok::Lt,
            b'>' => Tok::Gt,
            b'!' => Tok::Bang,
            b'&' => Tok::BitAnd,
            b'|' => Tok::BitOr,
            b'^' => Tok::BitXor,
            other => return Err(format!("Unexpected character '{}'", other as char)),
        };
        out.push(single);
        i += 1;
    }
    out.push(Tok::Eof);
    Ok(out)
}

// ── AST ──────────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum Stmt {
    Block(Vec<Stmt>),
    VarDecl(Vec<(String, Option<Expr>)>),
    Expr(Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Box<Stmt>),
    ForIn(String, Expr, Box<Stmt>),
    Return(Option<Expr>),
    Break,
    Continue,
    FnDecl(String, Vec<String>, Vec<Stmt>),
    TryCatch(Vec<Stmt>, Option<(String, Vec<Stmt>)>, Option<Vec<Stmt>>),
    Throw(Expr),
    Empty,
}

#[derive(Debug, Clone)]
enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Undefined,
    Ident(String),
    Array(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Function(Vec<String>, Vec<Stmt>),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Assign(AssignOp, Box<Expr>, Box<Expr>),
    Update(bool, bool, Box<Expr>), // (is_inc, is_prefix, target)
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Member(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    New(Box<Expr>, Vec<Expr>),
}

#[derive(Debug, Clone, Copy)]
enum UnaryOp {
    Neg,
    Not,
    Pos,
    Typeof,
}

#[derive(Debug, Clone, Copy)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

#[derive(Debug, Clone, Copy)]
enum AssignOp {
    Eq,
    Add,
    Sub,
    Mul,
    Div,
}

// ── Parser ───────────────────────────────────────────────────────────────────────────────────────

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn new(toks: Vec<Tok>) -> Self {
        Self { toks, pos: 0 }
    }

    fn peek(&self) -> &Tok {
        self.toks.get(self.pos).unwrap_or(&Tok::Eof)
    }

    fn peek_n(&self, n: usize) -> &Tok {
        self.toks.get(self.pos + n).unwrap_or(&Tok::Eof)
    }

    fn bump(&mut self) -> Tok {
        let t = self.peek().clone();
        if self.pos < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s == kw)
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat(&mut self, tok: &Tok) -> bool {
        if self.peek() == tok {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, tok: &Tok) -> Result<(), String> {
        if self.peek() == tok {
            self.bump();
            Ok(())
        } else {
            Err(format!("Expected {:?}, found {:?}", tok, self.peek()))
        }
    }

    fn expect_ident(&mut self) -> Result<String, String> {
        match self.bump() {
            Tok::Ident(s) => Ok(s),
            other => Err(format!("Expected identifier, found {:?}", other)),
        }
    }

    fn parse_program(&mut self) -> Result<Vec<Stmt>, String> {
        let mut out = Vec::new();
        while !matches!(self.peek(), Tok::Eof) {
            out.push(self.parse_stmt()?);
        }
        Ok(out)
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect(&Tok::LBrace)?;
        let mut out = Vec::new();
        while !matches!(self.peek(), Tok::RBrace | Tok::Eof) {
            out.push(self.parse_stmt()?);
        }
        self.expect(&Tok::RBrace)?;
        Ok(out)
    }

    fn parse_stmt(&mut self) -> Result<Stmt, String> {
        if self.eat(&Tok::Semi) {
            return Ok(Stmt::Empty);
        }
        if matches!(self.peek(), Tok::LBrace) {
            return Ok(Stmt::Block(self.parse_block()?));
        }
        if self.eat_kw("async") && self.is_kw("function") {
            // Treat `async function` identically to `function` (sync execution)
        }
        if self.eat_kw("function") {
            let name = self.expect_ident()?;
            let params = self.parse_param_list()?;
            let body = self.parse_block()?;
            return Ok(Stmt::FnDecl(name, params, body));
        }
        if self.eat_kw("var") || self.eat_kw("let") || self.eat_kw("const") {
            let decls = self.parse_var_decls()?;
            self.eat(&Tok::Semi);
            return Ok(Stmt::VarDecl(decls));
        }
        if self.eat_kw("if") {
            self.expect(&Tok::LParen)?;
            let cond = self.parse_expr()?;
            self.expect(&Tok::RParen)?;
            let then_b = Box::new(self.parse_stmt()?);
            let else_b = if self.eat_kw("else") {
                Some(Box::new(self.parse_stmt()?))
            } else {
                None
            };
            return Ok(Stmt::If(cond, then_b, else_b));
        }
        if self.eat_kw("while") {
            self.expect(&Tok::LParen)?;
            let cond = self.parse_expr()?;
            self.expect(&Tok::RParen)?;
            let body = Box::new(self.parse_stmt()?);
            return Ok(Stmt::While(cond, body));
        }
        if self.eat_kw("for") {
            self.expect(&Tok::LParen)?;
            // Check `for (var k in obj)` or `for (k in obj)`
            let save = self.pos;
            let _ = self.eat_kw("var") || self.eat_kw("let") || self.eat_kw("const");
            if let Tok::Ident(kname) = self.peek().clone() {
                if matches!(self.peek_n(1), Tok::Ident(s) if s == "in" || s == "of") {
                    self.bump();
                    self.bump();
                    let iter_expr = self.parse_expr()?;
                    self.expect(&Tok::RParen)?;
                    let body = Box::new(self.parse_stmt()?);
                    return Ok(Stmt::ForIn(kname, iter_expr, body));
                }
            }
            self.pos = save;
            let init = if self.eat(&Tok::Semi) {
                None
            } else if self.eat_kw("var") || self.eat_kw("let") || self.eat_kw("const") {
                let d = self.parse_var_decls()?;
                self.expect(&Tok::Semi)?;
                Some(Box::new(Stmt::VarDecl(d)))
            } else {
                let e = self.parse_expr()?;
                self.expect(&Tok::Semi)?;
                Some(Box::new(Stmt::Expr(e)))
            };
            let cond = if self.eat(&Tok::Semi) {
                None
            } else {
                let e = self.parse_expr()?;
                self.expect(&Tok::Semi)?;
                Some(e)
            };
            let step = if self.eat(&Tok::RParen) {
                None
            } else {
                let e = self.parse_expr()?;
                self.expect(&Tok::RParen)?;
                Some(e)
            };
            let body = Box::new(self.parse_stmt()?);
            return Ok(Stmt::For(init, cond, step, body));
        }
        if self.eat_kw("return") {
            let val = if matches!(self.peek(), Tok::Semi | Tok::RBrace | Tok::Eof) {
                None
            } else {
                Some(self.parse_expr()?)
            };
            self.eat(&Tok::Semi);
            return Ok(Stmt::Return(val));
        }
        if self.eat_kw("break") {
            self.eat(&Tok::Semi);
            return Ok(Stmt::Break);
        }
        if self.eat_kw("continue") {
            self.eat(&Tok::Semi);
            return Ok(Stmt::Continue);
        }
        if self.eat_kw("throw") {
            let e = self.parse_expr()?;
            self.eat(&Tok::Semi);
            return Ok(Stmt::Throw(e));
        }
        if self.eat_kw("try") {
            let try_b = self.parse_block()?;
            let catch_b = if self.eat_kw("catch") {
                let var = if self.eat(&Tok::LParen) {
                    let v = self.expect_ident()?;
                    self.expect(&Tok::RParen)?;
                    v
                } else {
                    "e".to_string()
                };
                Some((var, self.parse_block()?))
            } else {
                None
            };
            let fin_b = if self.eat_kw("finally") {
                Some(self.parse_block()?)
            } else {
                None
            };
            return Ok(Stmt::TryCatch(try_b, catch_b, fin_b));
        }
        let expr = self.parse_expr()?;
        self.eat(&Tok::Semi);
        Ok(Stmt::Expr(expr))
    }

    fn parse_var_decls(&mut self) -> Result<Vec<(String, Option<Expr>)>, String> {
        let mut out = Vec::new();
        // Support simple destructuring: `const { app, action, core } = require("photoshop")`
        if self.eat(&Tok::LBrace) {
            let mut keys = Vec::new();
            while !matches!(self.peek(), Tok::RBrace | Tok::Eof) {
                keys.push(self.expect_ident()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(&Tok::RBrace)?;
            self.expect(&Tok::Eq)?;
            let rhs = self.parse_expr()?;
            let tmp = "__russet_destruct".to_string();
            out.push((tmp.clone(), Some(rhs)));
            for k in keys {
                out.push((
                    k.clone(),
                    Some(Expr::Member(Box::new(Expr::Ident(tmp.clone())), k)),
                ));
            }
            return Ok(out);
        }
        loop {
            let name = self.expect_ident()?;
            let init = if self.eat(&Tok::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            out.push((name, init));
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        Ok(out)
    }

    fn parse_param_list(&mut self) -> Result<Vec<String>, String> {
        self.expect(&Tok::LParen)?;
        let mut params = Vec::new();
        while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
            params.push(self.expect_ident()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(&Tok::RParen)?;
        Ok(params)
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_assign()
    }

    fn parse_assign(&mut self) -> Result<Expr, String> {
        let lhs = self.parse_ternary()?;
        let op = match self.peek() {
            Tok::Eq => Some(AssignOp::Eq),
            Tok::PlusEq => Some(AssignOp::Add),
            Tok::MinusEq => Some(AssignOp::Sub),
            Tok::StarEq => Some(AssignOp::Mul),
            Tok::SlashEq => Some(AssignOp::Div),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            let rhs = self.parse_assign()?;
            return Ok(Expr::Assign(op, Box::new(lhs), Box::new(rhs)));
        }
        Ok(lhs)
    }

    fn parse_ternary(&mut self) -> Result<Expr, String> {
        let cond = self.parse_or()?;
        if self.eat(&Tok::Question) {
            let t = self.parse_assign()?;
            self.expect(&Tok::Colon)?;
            let f = self.parse_assign()?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(t), Box::new(f)));
        }
        Ok(cond)
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_and()?;
        while self.eat(&Tok::OrOr) {
            let rhs = self.parse_and()?;
            lhs = Expr::Binary(BinOp::Or, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_bitor()?;
        while self.eat(&Tok::AndAnd) {
            let rhs = self.parse_bitor()?;
            lhs = Expr::Binary(BinOp::And, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_bitor(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_bitxor()?;
        while self.eat(&Tok::BitOr) {
            let rhs = self.parse_bitxor()?;
            lhs = Expr::Binary(BinOp::BitOr, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_bitand()?;
        while self.eat(&Tok::BitXor) {
            let rhs = self.parse_bitand()?;
            lhs = Expr::Binary(BinOp::BitXor, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_eq()?;
        while self.eat(&Tok::BitAnd) {
            let rhs = self.parse_eq()?;
            lhs = Expr::Binary(BinOp::BitAnd, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_eq(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_rel()?;
        loop {
            let op = match self.peek() {
                Tok::EqEq | Tok::EqEqEq => BinOp::Eq,
                Tok::BangEq | Tok::BangEqEq => BinOp::Ne,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_rel()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_rel(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_shift()?;
        loop {
            let op = match self.peek() {
                Tok::Lt => BinOp::Lt,
                Tok::Le => BinOp::Le,
                Tok::Gt => BinOp::Gt,
                Tok::Ge => BinOp::Ge,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_shift()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_add()?;
        loop {
            let op = match self.peek() {
                Tok::Shl => BinOp::Shl,
                Tok::Shr => BinOp::Shr,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_add()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_mul()?;
        loop {
            let op = match self.peek() {
                Tok::Plus => BinOp::Add,
                Tok::Minus => BinOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_mul()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek() {
                Tok::Star => BinOp::Mul,
                Tok::Slash => BinOp::Div,
                Tok::Percent => BinOp::Rem,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if self.eat_kw("await") {
            return self.parse_unary();
        }
        if self.eat(&Tok::Minus) {
            return Ok(Expr::Unary(UnaryOp::Neg, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Tok::Plus) {
            return Ok(Expr::Unary(UnaryOp::Pos, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Tok::Bang) {
            return Ok(Expr::Unary(UnaryOp::Not, Box::new(self.parse_unary()?)));
        }
        if self.eat_kw("typeof") {
            return Ok(Expr::Unary(UnaryOp::Typeof, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Tok::PlusPlus) {
            return Ok(Expr::Update(true, true, Box::new(self.parse_unary()?)));
        }
        if self.eat(&Tok::MinusMinus) {
            return Ok(Expr::Update(false, true, Box::new(self.parse_unary()?)));
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr, String> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat(&Tok::Dot) {
                let prop = self.expect_ident()?;
                expr = Expr::Member(Box::new(expr), prop);
            } else if self.eat(&Tok::LBracket) {
                let idx = self.parse_expr()?;
                self.expect(&Tok::RBracket)?;
                expr = Expr::Index(Box::new(expr), Box::new(idx));
            } else if self.eat(&Tok::LParen) {
                let mut args = Vec::new();
                while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
                    args.push(self.parse_expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RParen)?;
                expr = Expr::Call(Box::new(expr), args);
            } else if self.eat(&Tok::PlusPlus) {
                expr = Expr::Update(true, false, Box::new(expr));
            } else if self.eat(&Tok::MinusMinus) {
                expr = Expr::Update(false, false, Box::new(expr));
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        if self.eat_kw("new") {
            let mut ctor = self.parse_primary()?;
            while self.eat(&Tok::Dot) {
                let prop = self.expect_ident()?;
                ctor = Expr::Member(Box::new(ctor), prop);
            }
            let mut args = Vec::new();
            if self.eat(&Tok::LParen) {
                while !matches!(self.peek(), Tok::RParen | Tok::Eof) {
                    args.push(self.parse_expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RParen)?;
            }
            return Ok(Expr::New(Box::new(ctor), args));
        }
        if self.eat_kw("async") {
            // `async () => { ... }` or `async function(...) { ... }`
            if self.is_kw("function") || matches!(self.peek(), Tok::LParen) {
                return self.parse_primary();
            }
        }
        if self.eat_kw("function") {
            // Optional function name in function expression
            if matches!(self.peek(), Tok::Ident(_)) {
                self.bump();
            }
            let params = self.parse_param_list()?;
            let body = self.parse_block()?;
            return Ok(Expr::Function(params, body));
        }
        if self.eat_kw("true") {
            return Ok(Expr::Bool(true));
        }
        if self.eat_kw("false") {
            return Ok(Expr::Bool(false));
        }
        if self.eat_kw("null") {
            return Ok(Expr::Null);
        }
        if self.eat_kw("undefined") {
            return Ok(Expr::Undefined);
        }
        match self.peek().clone() {
            Tok::Number(n) => {
                self.bump();
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s))
            }
            Tok::Ident(s) => {
                // Single-arg arrow function `x => ...`
                if matches!(self.peek_n(1), Tok::Arrow) {
                    self.bump();
                    self.bump();
                    let body = if matches!(self.peek(), Tok::LBrace) {
                        self.parse_block()?
                    } else {
                        vec![Stmt::Return(Some(self.parse_expr()?))]
                    };
                    return Ok(Expr::Function(vec![s], body));
                }
                self.bump();
                Ok(Expr::Ident(s))
            }
            Tok::LParen => {
                // Check arrow function `(a, b) => ...`
                let save = self.pos;
                if let Ok(params) = self.parse_param_list() {
                    if self.eat(&Tok::Arrow) {
                        let body = if matches!(self.peek(), Tok::LBrace) {
                            self.parse_block()?
                        } else {
                            vec![Stmt::Return(Some(self.parse_expr()?))]
                        };
                        return Ok(Expr::Function(params, body));
                    }
                }
                self.pos = save;
                self.bump();
                let e = self.parse_expr()?;
                self.expect(&Tok::RParen)?;
                Ok(e)
            }
            Tok::LBracket => {
                self.bump();
                let mut items = Vec::new();
                while !matches!(self.peek(), Tok::RBracket | Tok::Eof) {
                    items.push(self.parse_expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RBracket)?;
                Ok(Expr::Array(items))
            }
            Tok::LBrace => {
                self.bump();
                let mut pairs = Vec::new();
                while !matches!(self.peek(), Tok::RBrace | Tok::Eof) {
                    let key = match self.bump() {
                        Tok::Ident(k) | Tok::Str(k) => k,
                        Tok::Number(n) => n.to_string(),
                        other => return Err(format!("Expected object key, found {:?}", other)),
                    };
                    self.expect(&Tok::Colon)?;
                    let val = self.parse_expr()?;
                    pairs.push((key, val));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(&Tok::RBrace)?;
                Ok(Expr::Object(pairs))
            }
            other => Err(format!("Unexpected token {:?}", other)),
        }
    }
}

// ── Runtime Values & Interpreter ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum JsVal {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Array(Vec<JsVal>),
    Object(BTreeMap<String, JsVal>),
    Function(Vec<String>, Vec<Stmt>),
    HostRef(HostKind),
}

#[derive(Debug, Clone)]
enum HostKind {
    App,
    Dollar,
    Math,
    Json,
    DateClass,
    Documents,
    Document(usize),
    ArtLayers(usize),
    ArtLayer(usize, LayerId),
    Selection(usize),
    UxpPhotoshop,
    UxpAction,
    UxpCore,
    UxpImaging,
    UxpModule,
    UxpStorage,
    UxpLocalFileSystem,
    UxpFolder(String),
    UxpFile(String),
    FileClass,
    FolderClass,
    FileObj(usize),
    FolderObj(String),
    ScriptUiWindow(usize),
    ScriptUiControl(usize, usize),
    ActionDescriptor(usize),
    ActionReference(usize),
    ActionList(usize),
    AppPreferences,
    AppColor(bool),
    AppColorRgb(bool),
}

impl JsVal {
    fn is_truthy(&self) -> bool {
        match self {
            JsVal::Undefined | JsVal::Null => false,
            JsVal::Bool(b) => *b,
            JsVal::Num(n) => *n != 0.0 && !n.is_nan(),
            JsVal::Str(s) => !s.is_empty(),
            _ => true,
        }
    }

    fn as_num(&self) -> f64 {
        match self {
            JsVal::Num(n) => *n,
            JsVal::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            JsVal::Str(s) => s.trim().parse::<f64>().unwrap_or(0.0),
            JsVal::Object(m) => m.get("value").map(|v| v.as_num()).unwrap_or(0.0),
            _ => 0.0,
        }
    }

    fn to_display_string(&self) -> String {
        match self {
            JsVal::Undefined => "undefined".into(),
            JsVal::Null => "null".into(),
            JsVal::Bool(b) => b.to_string(),
            JsVal::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            JsVal::Str(s) => s.clone(),
            JsVal::Array(a) => format!(
                "[{}]",
                a.iter()
                    .map(|v| v.to_display_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            JsVal::Object(_) => "[object Object]".into(),
            JsVal::Function(_, _) => "[Function]".into(),
            JsVal::HostRef(k) => format!("[Photoshop {:?}]", k),
        }
    }

    fn to_json(&self) -> serde_json::Value {
        match self {
            JsVal::Undefined | JsVal::Null => serde_json::Value::Null,
            JsVal::Bool(b) => serde_json::Value::Bool(*b),
            JsVal::Num(n) => serde_json::json!(*n),
            JsVal::Str(s) => serde_json::Value::String(s.clone()),
            JsVal::Array(a) => serde_json::Value::Array(a.iter().map(|v| v.to_json()).collect()),
            JsVal::Object(m) => {
                let mut obj = serde_json::Map::new();
                for (k, v) in m {
                    obj.insert(k.clone(), v.to_json());
                }
                serde_json::Value::Object(obj)
            }
            _ => serde_json::Value::String(self.to_display_string()),
        }
    }

    fn from_json(v: &serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => JsVal::Null,
            serde_json::Value::Bool(b) => JsVal::Bool(*b),
            serde_json::Value::Number(n) => JsVal::Num(n.as_f64().unwrap_or(0.0)),
            serde_json::Value::String(s) => JsVal::Str(s.clone()),
            serde_json::Value::Array(a) => JsVal::Array(a.iter().map(Self::from_json).collect()),
            serde_json::Value::Object(m) => {
                let mut out = BTreeMap::new();
                for (k, val) in m {
                    out.insert(k.clone(), Self::from_json(val));
                }
                JsVal::Object(out)
            }
        }
    }
}

enum Flow {
    None(JsVal),
    Return(JsVal),
    Break,
    Continue,
}

#[derive(Debug, Clone)]
struct OpenFileHandle {
    path: PathBuf,
    mode: String,
    lines: Vec<String>,
    cursor: usize,
    out_buf: String,
    is_open: bool,
}

#[derive(Debug, Clone)]
struct ScriptUiCtrlState {
    id: String,
    kind: String,
    text: String,
    value: f64,
    bool_value: bool,
    min_value: f64,
    max_value: f64,
    items: Vec<String>,
    selected_index: usize,
    children: Vec<usize>,
}

#[derive(Debug, Clone)]
struct ScriptUiWinState {
    title: String,
    root_children: Vec<usize>,
    controls: Vec<ScriptUiCtrlState>,
}

impl ScriptUiWinState {
    fn build_widget(&self, cid: usize) -> ScriptUiWidget {
        let c = &self.controls[cid];
        ScriptUiWidget {
            id: c.id.clone(),
            kind: c.kind.clone(),
            text: c.text.clone(),
            value: c.value,
            bool_value: c.bool_value,
            min_value: c.min_value,
            max_value: c.max_value,
            items: c.items.clone(),
            selected_index: c.selected_index,
            children: c.children.iter().map(|&ch| self.build_widget(ch)).collect(),
        }
    }

    fn export_widgets(&self) -> Vec<ScriptUiWidget> {
        self.root_children
            .iter()
            .map(|&cid| self.build_widget(cid))
            .collect()
    }

    fn apply_result(&mut self, res: &ScriptUiResult) {
        for c in &mut self.controls {
            if let Some(t) = res.text_values.get(&c.id) {
                c.text = t.clone();
            }
            if let Some(&n) = res.num_values.get(&c.id) {
                c.value = n;
            }
            if let Some(&b) = res.bool_values.get(&c.id) {
                c.bool_value = b;
            }
            if let Some(&s) = res.selection_indices.get(&c.id) {
                c.selected_index = s;
            }
        }
    }
}

struct Interpreter {
    scopes: Vec<HashMap<String, JsVal>>,
    descriptors: Vec<PsDescriptor>,
    references: Vec<Vec<PsReference>>,
    lists: Vec<Vec<PsValue>>,
    files: Vec<OpenFileHandle>,
    script_ui_windows: Vec<ScriptUiWinState>,
    hires_timer_last: std::cell::Cell<std::time::Instant>,
    history_states: Vec<Option<Arc<SelectionMask>>>,
    doc_history_token: HashMap<usize, usize>,
    pending_gpu_batch: Option<(usize, LayerId, Vec<GpuBatchOp>)>,
    ruler_units: f64,
    step_budget: usize,
}

impl Interpreter {
    fn new() -> Self {
        let mut globals = HashMap::new();
        globals.insert("app".into(), JsVal::HostRef(HostKind::App));
        globals.insert("$".into(), JsVal::HostRef(HostKind::Dollar));
        globals.insert("Math".into(), JsVal::HostRef(HostKind::Math));
        globals.insert("JSON".into(), JsVal::HostRef(HostKind::Json));
        globals.insert("Date".into(), JsVal::HostRef(HostKind::DateClass));
        globals.insert("File".into(), JsVal::HostRef(HostKind::FileClass));
        globals.insert("Folder".into(), JsVal::HostRef(HostKind::FolderClass));
        // Standard Photoshop ExtendScript enum objects
        let mut dm = BTreeMap::new();
        dm.insert("ALL".into(), JsVal::Num(1.0));
        dm.insert("ERROR".into(), JsVal::Num(2.0));
        dm.insert("NO".into(), JsVal::Num(3.0));
        globals.insert("DialogModes".into(), JsVal::Object(dm));

        let mut bm = BTreeMap::new();
        for name in [
            "NORMAL",
            "DISSOLVE",
            "DARKEN",
            "MULTIPLY",
            "COLORBURN",
            "LINEARBURN",
            "LIGHTEN",
            "SCREEN",
            "COLORDODGE",
            "LINEARDODGE",
            "OVERLAY",
            "SOFTLIGHT",
            "HARDLIGHT",
            "VIVIDLIGHT",
            "LINEARLIGHT",
            "PINLIGHT",
            "HARDMIX",
            "DIFFERENCE",
            "EXCLUSION",
            "SUBTRACT",
            "DIVIDE",
            "HUE",
            "SATURATION",
            "COLOR",
            "LUMINOSITY",
        ] {
            bm.insert(name.into(), JsVal::Str(name.into()));
        }
        globals.insert("ColorBlendMode".into(), JsVal::Object(bm.clone()));
        globals.insert("BlendMode".into(), JsVal::Object(bm));

        let mut so = BTreeMap::new();
        so.insert("DONOTSAVECHANGES".into(), JsVal::Num(2.0));
        so.insert("PROMPTTOSAVECHANGES".into(), JsVal::Num(3.0));
        so.insert("SAVECHANGES".into(), JsVal::Num(1.0));
        globals.insert("SaveOptions".into(), JsVal::Object(so));

        let mut units = BTreeMap::new();
        units.insert("PIXELS".into(), JsVal::Num(1.0));
        units.insert("INCHES".into(), JsVal::Num(2.0));
        units.insert("CM".into(), JsVal::Num(3.0));
        units.insert("MM".into(), JsVal::Num(4.0));
        units.insert("POINTS".into(), JsVal::Num(5.0));
        units.insert("PICAS".into(), JsVal::Num(6.0));
        units.insert("PERCENT".into(), JsVal::Num(7.0));
        globals.insert("Units".into(), JsVal::Object(units));

        let mut rt = BTreeMap::new();
        rt.insert("TEXTCONTENTS".into(), JsVal::Num(1.0));
        rt.insert("SHAPE".into(), JsVal::Num(2.0));
        rt.insert("FILLCONTENT".into(), JsVal::Num(3.0));
        rt.insert("LAYERCLIPPINGPATH".into(), JsVal::Num(4.0));
        rt.insert("ENTIRELAYER".into(), JsVal::Num(5.0));
        rt.insert("LINKEDLAYERS".into(), JsVal::Num(6.0));
        globals.insert("RasterizeType".into(), JsVal::Object(rt));

        Self {
            scopes: vec![globals],
            descriptors: Vec::new(),
            references: Vec::new(),
            lists: Vec::new(),
            files: Vec::new(),
            script_ui_windows: Vec::new(),
            hires_timer_last: std::cell::Cell::new(std::time::Instant::now()),
            history_states: vec![None],
            doc_history_token: HashMap::new(),
            pending_gpu_batch: None,
            ruler_units: 1.0,
            step_budget: 2_000_000,
        }
    }

    fn flush_gpu_batch(&mut self, ctx: &mut ScriptContext<'_>, writeback: bool) {
        let Some((didx, lid, ops)) = self.pending_gpu_batch.take() else {
            return;
        };
        if ops.is_empty() {
            return;
        }
        let Some(eng) = ctx.engine.as_deref() else {
            return;
        };
        let Some(doc) = ctx.documents.get_mut(didx) else {
            return;
        };
        let Some(layer) = doc.layer_mut(lid) else {
            return;
        };
        let LayerContent::Raster(ref mut arc_surf) = layer.content else {
            return;
        };
        if let Some(updated) = eng.execute_batch(arc_surf, &ops, writeback) {
            *arc_surf = Arc::new(updated);
            doc.revision += 1;
        }
    }

    fn try_enqueue_gpu_op(
        &mut self,
        didx: usize,
        lid: LayerId,
        op: GpuBatchOp,
        ctx: &mut ScriptContext<'_>,
    ) -> bool {
        let supported = ctx
            .engine
            .as_deref()
            .is_some_and(|eng| eng.supports_gpu_batch_op(&op));
        if !supported {
            return false;
        }
        let eligible = ctx.documents.get(didx).is_some_and(|doc| {
            doc.selection.is_none()
                && doc
                    .layer(lid)
                    .and_then(|l| l.raster_surface())
                    .is_some_and(|s| s.depth() == PixelDepth::U8 && s.width() > 0 && s.height() > 0)
        });
        if !eligible {
            return false;
        }
        let same_target = self
            .pending_gpu_batch
            .as_ref()
            .is_some_and(|(pd, pl, _)| *pd == didx && *pl == lid);
        if !same_target {
            self.flush_gpu_batch(ctx, true);
            self.pending_gpu_batch = Some((didx, lid, vec![op]));
        } else if let Some((_, _, ref mut ops)) = self.pending_gpu_batch {
            ops.push(op);
        }
        true
    }

    fn tick(&mut self) -> Result<(), String> {
        if self.step_budget == 0 {
            return Err("ExtendScript step limit exceeded (infinite loop protection)".into());
        }
        self.step_budget -= 1;
        Ok(())
    }

    fn get_var(&self, name: &str) -> JsVal {
        for sc in self.scopes.iter().rev() {
            if let Some(v) = sc.get(name) {
                return v.clone();
            }
        }
        JsVal::Undefined
    }

    fn set_var(&mut self, name: &str, val: JsVal) {
        for sc in self.scopes.iter_mut().rev() {
            if sc.contains_key(name) {
                sc.insert(name.to_string(), val);
                return;
            }
        }
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), val);
        }
    }

    fn decl_var(&mut self, name: &str, val: JsVal) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name.to_string(), val);
        }
    }

    fn eval_program(
        &mut self,
        stmts: &[Stmt],
        ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        // Hoist top-level function declarations
        for s in stmts {
            if let Stmt::FnDecl(name, params, body) = s {
                self.decl_var(name, JsVal::Function(params.clone(), body.clone()));
            }
        }
        let mut last = JsVal::Undefined;
        for s in stmts {
            match self.eval_stmt(s, ctx)? {
                Flow::None(v) => last = v,
                Flow::Return(v) => return Ok(v),
                Flow::Break | Flow::Continue => {}
            }
        }
        Ok(last)
    }

    fn eval_stmt(&mut self, stmt: &Stmt, ctx: &mut ScriptContext<'_>) -> Result<Flow, String> {
        self.tick()?;
        match stmt {
            Stmt::Empty => Ok(Flow::None(JsVal::Undefined)),
            Stmt::Block(stmts) => {
                // Hoist nested function declarations within blocks (ExtendScript / ES5)
                for s in stmts {
                    if let Stmt::FnDecl(name, params, body) = s {
                        self.decl_var(name, JsVal::Function(params.clone(), body.clone()));
                    }
                }
                let mut last = JsVal::Undefined;
                for s in stmts {
                    match self.eval_stmt(s, ctx)? {
                        Flow::None(v) => last = v,
                        other => return Ok(other),
                    }
                }
                Ok(Flow::None(last))
            }
            Stmt::FnDecl(name, params, body) => {
                self.decl_var(name, JsVal::Function(params.clone(), body.clone()));
                Ok(Flow::None(JsVal::Undefined))
            }
            Stmt::VarDecl(decls) => {
                for (name, init) in decls {
                    let v = match init {
                        Some(e) => self.eval_expr(e, ctx)?,
                        None => JsVal::Undefined,
                    };
                    self.decl_var(name, v);
                }
                Ok(Flow::None(JsVal::Undefined))
            }
            Stmt::Expr(e) => Ok(Flow::None(self.eval_expr(e, ctx)?)),
            Stmt::If(cond, then_b, else_b) => {
                if self.eval_expr(cond, ctx)?.is_truthy() {
                    self.eval_stmt(then_b, ctx)
                } else if let Some(eb) = else_b {
                    self.eval_stmt(eb, ctx)
                } else {
                    Ok(Flow::None(JsVal::Undefined))
                }
            }
            Stmt::While(cond, body) => {
                while self.eval_expr(cond, ctx)?.is_truthy() {
                    match self.eval_stmt(body, ctx)? {
                        Flow::None(_) | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::None(JsVal::Undefined))
            }
            Stmt::For(init, cond, step, body) => {
                if let Some(i) = init {
                    self.eval_stmt(i, ctx)?;
                }
                loop {
                    if let Some(c) = cond {
                        if !self.eval_expr(c, ctx)?.is_truthy() {
                            break;
                        }
                    }
                    match self.eval_stmt(body, ctx)? {
                        Flow::None(_) | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                    if let Some(st) = step {
                        self.eval_expr(st, ctx)?;
                    }
                }
                Ok(Flow::None(JsVal::Undefined))
            }
            Stmt::ForIn(var, iter_expr, body) => {
                let target = self.eval_expr(iter_expr, ctx)?;
                let items: Vec<JsVal> = match target {
                    JsVal::Array(a) => a,
                    JsVal::Object(m) => m.keys().map(|k| JsVal::Str(k.clone())).collect(),
                    _ => Vec::new(),
                };
                for item in items {
                    self.decl_var(var, item);
                    match self.eval_stmt(body, ctx)? {
                        Flow::None(_) | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
                Ok(Flow::None(JsVal::Undefined))
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(ex) => self.eval_expr(ex, ctx)?,
                    None => JsVal::Undefined,
                };
                Ok(Flow::Return(v))
            }
            Stmt::Break => Ok(Flow::Break),
            Stmt::Continue => Ok(Flow::Continue),
            Stmt::Throw(e) => {
                let v = self.eval_expr(e, ctx)?;
                Err(v.to_display_string())
            }
            Stmt::TryCatch(try_b, catch_b, fin_b) => {
                let res = self.eval_stmt(&Stmt::Block(try_b.clone()), ctx);
                let out = match res {
                    Ok(fl) => Ok(fl),
                    Err(err_msg) => {
                        if let Some((var, cb)) = catch_b {
                            let mut err_obj = BTreeMap::new();
                            err_obj.insert("message".into(), JsVal::Str(err_msg));
                            self.decl_var(var, JsVal::Object(err_obj));
                            self.eval_stmt(&Stmt::Block(cb.clone()), ctx)
                        } else {
                            Err(err_msg)
                        }
                    }
                };
                if let Some(fb) = fin_b {
                    let _ = self.eval_stmt(&Stmt::Block(fb.clone()), ctx)?;
                }
                out
            }
        }
    }

    fn eval_expr(&mut self, expr: &Expr, ctx: &mut ScriptContext<'_>) -> Result<JsVal, String> {
        self.tick()?;
        match expr {
            Expr::Num(n) => Ok(JsVal::Num(*n)),
            Expr::Str(s) => Ok(JsVal::Str(s.clone())),
            Expr::Bool(b) => Ok(JsVal::Bool(*b)),
            Expr::Null => Ok(JsVal::Null),
            Expr::Undefined => Ok(JsVal::Undefined),
            Expr::Ident(name) => {
                let v = self.get_var(name);
                if matches!(v, JsVal::Undefined) && name == "activeDocument" {
                    return self.get_host_property(&HostKind::App, "activeDocument", ctx);
                }
                Ok(v)
            }
            Expr::Array(items) => {
                let mut v = Vec::with_capacity(items.len());
                for it in items {
                    v.push(self.eval_expr(it, ctx)?);
                }
                Ok(JsVal::Array(v))
            }
            Expr::Object(pairs) => {
                let mut m = BTreeMap::new();
                for (k, ex) in pairs {
                    m.insert(k.clone(), self.eval_expr(ex, ctx)?);
                }
                Ok(JsVal::Object(m))
            }
            Expr::Function(p, b) => Ok(JsVal::Function(p.clone(), b.clone())),
            Expr::Unary(op, inner) => {
                let v = self.eval_expr(inner, ctx)?;
                Ok(match op {
                    UnaryOp::Neg => JsVal::Num(-v.as_num()),
                    UnaryOp::Pos => JsVal::Num(v.as_num()),
                    UnaryOp::Not => JsVal::Bool(!v.is_truthy()),
                    UnaryOp::Typeof => JsVal::Str(
                        match v {
                            JsVal::Undefined => "undefined",
                            JsVal::Bool(_) => "boolean",
                            JsVal::Num(_) => "number",
                            JsVal::Str(_) => "string",
                            JsVal::Function(_, _) => "function",
                            _ => "object",
                        }
                        .into(),
                    ),
                })
            }
            Expr::Binary(op, lhs_e, rhs_e) => {
                if matches!(op, BinOp::And) {
                    let l = self.eval_expr(lhs_e, ctx)?;
                    return if !l.is_truthy() {
                        Ok(l)
                    } else {
                        self.eval_expr(rhs_e, ctx)
                    };
                }
                if matches!(op, BinOp::Or) {
                    let l = self.eval_expr(lhs_e, ctx)?;
                    return if l.is_truthy() {
                        Ok(l)
                    } else {
                        self.eval_expr(rhs_e, ctx)
                    };
                }
                let l = self.eval_expr(lhs_e, ctx)?;
                let r = self.eval_expr(rhs_e, ctx)?;
                Ok(match op {
                    BinOp::Add => match (&l, &r) {
                        (JsVal::Str(_), _) | (_, JsVal::Str(_)) => JsVal::Str(format!(
                            "{}{}",
                            l.to_display_string(),
                            r.to_display_string()
                        )),
                        _ => JsVal::Num(l.as_num() + r.as_num()),
                    },
                    BinOp::Sub => JsVal::Num(l.as_num() - r.as_num()),
                    BinOp::Mul => JsVal::Num(l.as_num() * r.as_num()),
                    BinOp::Div => JsVal::Num(l.as_num() / r.as_num()),
                    BinOp::Rem => JsVal::Num(l.as_num() % r.as_num()),
                    BinOp::Eq => JsVal::Bool(js_eq(&l, &r)),
                    BinOp::Ne => JsVal::Bool(!js_eq(&l, &r)),
                    BinOp::Lt => JsVal::Bool(l.as_num() < r.as_num()),
                    BinOp::Le => JsVal::Bool(l.as_num() <= r.as_num()),
                    BinOp::Gt => JsVal::Bool(l.as_num() > r.as_num()),
                    BinOp::Ge => JsVal::Bool(l.as_num() >= r.as_num()),
                    BinOp::BitAnd => JsVal::Num(((l.as_num() as i64) & (r.as_num() as i64)) as f64),
                    BinOp::BitOr => JsVal::Num(((l.as_num() as i64) | (r.as_num() as i64)) as f64),
                    BinOp::BitXor => JsVal::Num(((l.as_num() as i64) ^ (r.as_num() as i64)) as f64),
                    BinOp::Shl => {
                        JsVal::Num(((l.as_num() as i64) << (r.as_num() as u32 & 31)) as f64)
                    }
                    BinOp::Shr => {
                        JsVal::Num(((l.as_num() as i64) >> (r.as_num() as u32 & 31)) as f64)
                    }
                    BinOp::And | BinOp::Or => unreachable!(),
                })
            }
            Expr::Ternary(c, t, f) => {
                if self.eval_expr(c, ctx)?.is_truthy() {
                    self.eval_expr(t, ctx)
                } else {
                    self.eval_expr(f, ctx)
                }
            }
            Expr::Update(is_inc, is_prefix, target) => {
                let cur = self.eval_expr(target, ctx)?.as_num();
                let next = if *is_inc { cur + 1.0 } else { cur - 1.0 };
                self.assign_target(target, JsVal::Num(next), ctx)?;
                Ok(JsVal::Num(if *is_prefix { next } else { cur }))
            }
            Expr::Assign(op, target, rhs_e) => {
                let rhs = self.eval_expr(rhs_e, ctx)?;
                let val = match op {
                    AssignOp::Eq => rhs,
                    AssignOp::Add => {
                        let cur = self.eval_expr(target, ctx)?;
                        match (&cur, &rhs) {
                            (JsVal::Str(_), _) | (_, JsVal::Str(_)) => JsVal::Str(format!(
                                "{}{}",
                                cur.to_display_string(),
                                rhs.to_display_string()
                            )),
                            _ => JsVal::Num(cur.as_num() + rhs.as_num()),
                        }
                    }
                    AssignOp::Sub => {
                        JsVal::Num(self.eval_expr(target, ctx)?.as_num() - rhs.as_num())
                    }
                    AssignOp::Mul => {
                        JsVal::Num(self.eval_expr(target, ctx)?.as_num() * rhs.as_num())
                    }
                    AssignOp::Div => {
                        JsVal::Num(self.eval_expr(target, ctx)?.as_num() / rhs.as_num())
                    }
                };
                self.assign_target(target, val.clone(), ctx)?;
                Ok(val)
            }
            Expr::Member(obj_e, prop) => {
                let obj = self.eval_expr(obj_e, ctx)?;
                self.get_property(&obj, prop, ctx)
            }
            Expr::Index(obj_e, idx_e) => {
                let obj = self.eval_expr(obj_e, ctx)?;
                let idx = self.eval_expr(idx_e, ctx)?;
                self.get_index(&obj, &idx, ctx)
            }
            Expr::New(ctor_e, arg_es) => {
                let mut args = Vec::with_capacity(arg_es.len());
                for a in arg_es {
                    args.push(self.eval_expr(a, ctx)?);
                }
                let ctor_name = match ctor_e.as_ref() {
                    Expr::Ident(s) => s.clone(),
                    _ => self.eval_expr(ctor_e, ctx)?.to_display_string(),
                };
                self.construct(&ctor_name, args, ctx)
            }
            Expr::Call(callee_e, arg_es) => {
                let mut args = Vec::with_capacity(arg_es.len());
                for a in arg_es {
                    args.push(self.eval_expr(a, ctx)?);
                }
                if let Expr::Member(obj_e, method) = callee_e.as_ref() {
                    let obj = self.eval_expr(obj_e, ctx)?;
                    return self.call_method(obj, method, args, ctx);
                }
                if let Expr::Index(obj_e, idx_e) = callee_e.as_ref() {
                    let obj = self.eval_expr(obj_e, ctx)?;
                    let idx_val = self.eval_expr(idx_e, ctx)?;
                    if matches!(obj, JsVal::HostRef(_) | JsVal::Str(_) | JsVal::Array(_)) {
                        let method = idx_val.to_display_string();
                        return self.call_method(obj, &method, args, ctx);
                    }
                    let prop_val = self.get_index(&obj, &idx_val, ctx)?;
                    if let JsVal::Function(params, body) = prop_val {
                        return self.call_user_fn(&params, &body, args, ctx);
                    }
                    return Err(format!(
                        "Cannot call non-function: {}",
                        prop_val.to_display_string()
                    ));
                }
                if let Expr::Ident(fname) = callee_e.as_ref() {
                    if let Some(res) = self.try_call_global_builtin(fname, &args, ctx)? {
                        return Ok(res);
                    }
                }
                let callee = self.eval_expr(callee_e, ctx)?;
                match callee {
                    JsVal::Function(params, body) => self.call_user_fn(&params, &body, args, ctx),
                    other => Err(format!(
                        "Cannot call non-function: {}",
                        other.to_display_string()
                    )),
                }
            }
        }
    }

    fn call_user_fn(
        &mut self,
        params: &[String],
        body: &[Stmt],
        args: Vec<JsVal>,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        let mut frame = HashMap::new();
        for (i, p) in params.iter().enumerate() {
            frame.insert(p.clone(), args.get(i).cloned().unwrap_or(JsVal::Undefined));
        }
        // Hoist nested function declarations inside function bodies (ExtendScript / ES5)
        for s in body {
            if let Stmt::FnDecl(name, fp, fb) = s {
                frame.insert(name.clone(), JsVal::Function(fp.clone(), fb.clone()));
            }
        }
        self.scopes.push(frame);
        let mut ret = JsVal::Undefined;
        for s in body {
            match self.eval_stmt(s, ctx) {
                Ok(Flow::None(_)) => {}
                Ok(Flow::Return(v)) => {
                    ret = v;
                    break;
                }
                Ok(Flow::Break | Flow::Continue) => break,
                Err(e) => {
                    self.scopes.pop();
                    return Err(e);
                }
            }
        }
        self.scopes.pop();
        Ok(ret)
    }

    fn assign_target(
        &mut self,
        target: &Expr,
        val: JsVal,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<(), String> {
        match target {
            Expr::Ident(name) => {
                self.set_var(name, val);
                Ok(())
            }
            Expr::Member(obj_e, prop) => {
                let obj = self.eval_expr(obj_e, ctx)?;
                if let JsVal::HostRef(kind) = obj {
                    return self.set_host_property(kind, prop, val, ctx);
                }
                // Mutate object stored in variable (including nested `c.rgb.red = 255`)
                if let Expr::Ident(root_name) = obj_e.as_ref() {
                    let mut cur = self.get_var(root_name);
                    if let JsVal::Object(ref mut m) = cur {
                        m.insert(prop.clone(), val);
                        self.set_var(root_name, cur);
                    }
                    return Ok(());
                }
                if let Expr::Member(inner_obj, inner_prop) = obj_e.as_ref() {
                    if let Expr::Ident(root_name) = inner_obj.as_ref() {
                        let mut root = self.get_var(root_name);
                        if let JsVal::Object(ref mut m) = root {
                            if let Some(JsVal::Object(ref mut sub)) = m.get_mut(inner_prop) {
                                sub.insert(prop.clone(), val);
                            }
                            self.set_var(root_name, root);
                        }
                    }
                }
                Ok(())
            }
            Expr::Index(obj_e, idx_e) => {
                let obj = self.eval_expr(obj_e, ctx)?;
                let idx = self.eval_expr(idx_e, ctx)?;
                if let JsVal::HostRef(kind) = obj {
                    return self.set_host_property(kind, &idx.to_display_string(), val, ctx);
                }
                if let Expr::Ident(root_name) = obj_e.as_ref() {
                    let mut cur = self.get_var(root_name);
                    match (&mut cur, &idx) {
                        (JsVal::Array(arr), JsVal::Num(n)) => {
                            let i = (*n).max(0.0) as usize;
                            if i >= arr.len() {
                                arr.resize(i + 1, JsVal::Undefined);
                            }
                            arr[i] = val;
                        }
                        (JsVal::Object(m), _) => {
                            m.insert(idx.to_display_string(), val);
                        }
                        _ => {}
                    }
                    self.set_var(root_name, cur);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn construct(
        &mut self,
        name: &str,
        args: Vec<JsVal>,
        _ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        match name {
            "ActionDescriptor" => {
                let id = self.descriptors.len();
                self.descriptors.push(PsDescriptor {
                    name: String::new(),
                    class_id: String::new(),
                    fields: BTreeMap::new(),
                });
                Ok(JsVal::HostRef(HostKind::ActionDescriptor(id)))
            }
            "ActionReference" => {
                let id = self.references.len();
                self.references.push(Vec::new());
                Ok(JsVal::HostRef(HostKind::ActionReference(id)))
            }
            "ActionList" => {
                let id = self.lists.len();
                self.lists.push(Vec::new());
                Ok(JsVal::HostRef(HostKind::ActionList(id)))
            }
            "SolidColor" => {
                let mut rgb = BTreeMap::new();
                rgb.insert("red".into(), JsVal::Num(0.0));
                rgb.insert("green".into(), JsVal::Num(0.0));
                rgb.insert("blue".into(), JsVal::Num(0.0));
                rgb.insert("hexValue".into(), JsVal::Str("000000".into()));
                let mut m = BTreeMap::new();
                m.insert("rgb".into(), JsVal::Object(rgb));
                Ok(JsVal::Object(m))
            }
            "File" => {
                let raw = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                let path = PathBuf::from(expand_tilde_path(&raw));
                let id = self.files.len();
                self.files.push(OpenFileHandle {
                    path,
                    mode: String::new(),
                    lines: Vec::new(),
                    cursor: 0,
                    out_buf: String::new(),
                    is_open: false,
                });
                Ok(JsVal::HostRef(HostKind::FileObj(id)))
            }
            "Folder" => {
                let raw = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                Ok(JsVal::HostRef(HostKind::FolderObj(expand_tilde_path(&raw))))
            }
            "UnitValue" => {
                let v = args.first().map(|x| x.as_num()).unwrap_or(0.0);
                let u = args
                    .get(1)
                    .map(|x| x.to_display_string())
                    .unwrap_or_else(|| "px".into());
                let mut m = BTreeMap::new();
                m.insert("value".into(), JsVal::Num(v));
                m.insert("type".into(), JsVal::Str(u));
                Ok(JsVal::Object(m))
            }
            "Window" => {
                let title = args
                    .get(1)
                    .map(|v| v.to_display_string())
                    .unwrap_or_else(|| "Dialog".into());
                let wid = self.script_ui_windows.len();
                self.script_ui_windows.push(ScriptUiWinState {
                    title,
                    root_children: Vec::new(),
                    controls: Vec::new(),
                });
                Ok(JsVal::HostRef(HostKind::ScriptUiWindow(wid)))
            }
            "Date" => {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs_f64() * 1000.0)
                    .unwrap_or(0.0);
                let mut m = BTreeMap::new();
                m.insert("__date_ms".into(), JsVal::Num(ms));
                Ok(JsVal::Object(m))
            }
            "PNGSaveOptions" | "JPEGSaveOptions" | "PhotoshopSaveOptions" | "TiffSaveOptions" => {
                let mut m = BTreeMap::new();
                m.insert("__type".into(), JsVal::Str(name.into()));
                Ok(JsVal::Object(m))
            }
            _ => Ok(JsVal::Object(BTreeMap::new())),
        }
    }

    fn try_call_global_builtin(
        &mut self,
        name: &str,
        args: &[JsVal],
        ctx: &mut ScriptContext<'_>,
    ) -> Result<Option<JsVal>, String> {
        let res = match name {
            "alert" => {
                let msg = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                ctx.alerts.push(msg.clone());
                ctx.stdout.push(format!("[alert] {msg}"));
                if let Some(ref host) = ctx.host {
                    host.on_alert(&msg);
                }
                JsVal::Undefined
            }
            "confirm" => {
                let msg = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                let ok = ctx
                    .host
                    .as_ref()
                    .map(|h| h.on_confirm(&msg))
                    .unwrap_or(true);
                JsVal::Bool(ok)
            }
            "prompt" => {
                let msg = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                let def = args
                    .get(1)
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                if let Some(ref host) = ctx.host {
                    match host.on_prompt(&msg, &def) {
                        Some(s) => JsVal::Str(s),
                        None => JsVal::Null,
                    }
                } else {
                    JsVal::Str(def)
                }
            }
            "File" => {
                let raw = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                let path = PathBuf::from(expand_tilde_path(&raw));
                let id = self.files.len();
                self.files.push(OpenFileHandle {
                    path,
                    mode: String::new(),
                    lines: Vec::new(),
                    cursor: 0,
                    out_buf: String::new(),
                    is_open: false,
                });
                JsVal::HostRef(HostKind::FileObj(id))
            }
            "Folder" => {
                let raw = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                JsVal::HostRef(HostKind::FolderObj(expand_tilde_path(&raw)))
            }
            "charIDToTypeID" => {
                let s = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                JsVal::Num(char_id_to_type_id(&s) as f64)
            }
            "stringIDToTypeID" => {
                let s = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                JsVal::Num(ctx.intern_string_id(&s) as f64)
            }
            "typeIDToCharID" => {
                let id = args.first().map(|v| v.as_num() as i64).unwrap_or(0);
                JsVal::Str(type_id_to_char_id(id))
            }
            "typeIDToStringID" => {
                let id = args.first().map(|v| v.as_num() as i64).unwrap_or(0);
                JsVal::Str(ctx.resolve_type_id(id))
            }
            "executeAction" => {
                let event_id = args.first().map(|v| v.as_num() as i64).unwrap_or(0);
                let desc = match args.get(1) {
                    Some(JsVal::HostRef(HostKind::ActionDescriptor(idx))) => {
                        self.descriptors.get(*idx).cloned()
                    }
                    _ => None,
                };
                self.exec_action_descriptor(event_id, desc, ctx)?;
                JsVal::Undefined
            }
            "require" => {
                let mod_name = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                if mod_name == "photoshop" {
                    JsVal::HostRef(HostKind::UxpPhotoshop)
                } else if mod_name == "uxp" {
                    JsVal::HostRef(HostKind::UxpModule)
                } else {
                    JsVal::Object(BTreeMap::new())
                }
            }
            "parseInt" => {
                let s = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                let n = s.trim().parse::<i64>().unwrap_or(0);
                JsVal::Num(n as f64)
            }
            "parseFloat" => {
                let s = args
                    .first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                let n = s.trim().parse::<f64>().unwrap_or(0.0);
                JsVal::Num(n)
            }
            "isNaN" => JsVal::Bool(args.first().map(|v| v.as_num().is_nan()).unwrap_or(true)),
            "Number" => JsVal::Num(args.first().map(|v| v.as_num()).unwrap_or(0.0)),
            "String" => JsVal::Str(
                args.first()
                    .map(|v| v.to_display_string())
                    .unwrap_or_default(),
            ),
            "Boolean" => JsVal::Bool(args.first().map(|v| v.is_truthy()).unwrap_or(false)),
            "UnitValue" => {
                let v = args.first().map(|x| x.as_num()).unwrap_or(0.0);
                JsVal::Num(v)
            }
            _ => return Ok(None),
        };
        Ok(Some(res))
    }

    fn exec_action_descriptor(
        &mut self,
        event_id: i64,
        desc: Option<PsDescriptor>,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<(), String> {
        let ev = ctx.resolve_type_id(event_id);
        // Fast GPU-resident batching for ActionManager Levels, Brightness/Contrast, and Master Hue/Saturation
        if !ctx.documents.is_empty() {
            let didx = ctx.active_doc_idx.min(ctx.documents.len() - 1);
            if let Some(lid) = ctx
                .documents
                .get(didx)
                .filter(|d| d.selection.is_none())
                .and_then(|d| d.active_layer_id)
            {
                if let Some(ref d) = desc {
                    match ev.as_str() {
                        "Lvls" | "levels" => {
                            let mut params = LevelsParams::default();
                            if let Some(PsValue::List(items)) = d.fields.get("Adjs") {
                                for item in items {
                                    if let PsValue::Descriptor(ad) = item {
                                        let mut ch = LevelsChannel::default();
                                        if let Some(PsValue::List(inp)) = ad.fields.get("Inpt") {
                                            if inp.len() >= 2 {
                                                let ib = match inp[0] {
                                                    PsValue::Integer(v) => v,
                                                    PsValue::Double(v) => v.round() as i32,
                                                    _ => 0,
                                                };
                                                let iw = match inp[1] {
                                                    PsValue::Integer(v) => v,
                                                    PsValue::Double(v) => v.round() as i32,
                                                    _ => 255,
                                                };
                                                ch.input_black = ib.clamp(0, 253) as u8;
                                                ch.input_white =
                                                    iw.clamp(ch.input_black as i32 + 1, 255) as u8;
                                            }
                                        }
                                        if let Some(PsValue::List(outp)) = ad.fields.get("Otpt") {
                                            if outp.len() >= 2 {
                                                let ob = match outp[0] {
                                                    PsValue::Integer(v) => v,
                                                    PsValue::Double(v) => v.round() as i32,
                                                    _ => 0,
                                                };
                                                let ow = match outp[1] {
                                                    PsValue::Integer(v) => v,
                                                    PsValue::Double(v) => v.round() as i32,
                                                    _ => 255,
                                                };
                                                ch.output_black = ob.clamp(0, 255) as u8;
                                                ch.output_white = ow.clamp(0, 255) as u8;
                                            }
                                        }
                                        if let Some(g) = ad.get_f64("Gmm ") {
                                            ch.gamma = (g as f32).clamp(0.1, 9.99);
                                        }
                                        let ch_code = ad
                                            .fields
                                            .get("Chnl")
                                            .and_then(|v| match v {
                                                PsValue::Reference(refs) => {
                                                    refs.first().and_then(|r| match r {
                                                        PsReference::Enumerated {
                                                            value, ..
                                                        } => Some(value.as_str()),
                                                        _ => None,
                                                    })
                                                }
                                                _ => None,
                                            })
                                            .unwrap_or("Cmps");
                                        match ch_code {
                                            "Rd  " => params.red = ch,
                                            "Grn " => params.green = ch,
                                            "Bl  " => params.blue = ch,
                                            _ => params.rgb = ch,
                                        }
                                    }
                                }
                            }
                            let (r_l, g_l, b_l) = levels_luts_rgb8(params);
                            let op = GpuBatchOp::LutRgb8 {
                                r: Box::new(r_l),
                                g: Box::new(g_l),
                                b: Box::new(b_l),
                            };
                            if self.try_enqueue_gpu_op(didx, lid, op, ctx) {
                                ctx.actions_executed += 1;
                                return Ok(());
                            }
                        }
                        "BrgC" | "brightnessEvent" => {
                            let use_legacy = d.get_bool("useLegacy").unwrap_or(false);
                            if !use_legacy {
                                let b = d.get_i32("Brgh").unwrap_or(0);
                                let c = d.get_i32("Cntr").unwrap_or(0);
                                let lut = brightness_contrast_lut_rgb8(b, c);
                                let op = GpuBatchOp::LutRgb8 {
                                    r: Box::new(lut),
                                    g: Box::new(lut),
                                    b: Box::new(lut),
                                };
                                if self.try_enqueue_gpu_op(didx, lid, op, ctx) {
                                    ctx.actions_executed += 1;
                                    return Ok(());
                                }
                            }
                        }
                        "HStr" | "hueSaturation" => {
                            let colorize = d.get_bool("Clrz").unwrap_or(false);
                            if !colorize {
                                if let Some(PsValue::List(items)) = d.fields.get("Adjs") {
                                    if items.len() == 1 {
                                        if let PsValue::Descriptor(ad) = &items[0] {
                                            let is_master = !ad.fields.contains_key("LclR");
                                            if is_master {
                                                let hue = ad.get_i32("H   ").unwrap_or(0);
                                                let sat = ad.get_i32("Strt").unwrap_or(0);
                                                let light = ad.get_i32("Lght").unwrap_or(0);
                                                let op =
                                                    GpuBatchOp::HueSatMaster { hue, sat, light };
                                                if self.try_enqueue_gpu_op(didx, lid, op, ctx) {
                                                    ctx.actions_executed += 1;
                                                    return Ok(());
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        self.flush_gpu_batch(ctx, true);
        // Real AI Select Subject (`autoCutout`) via russet-ai BiRefNet / Apple Vision!
        if ev == "autoCutout" {
            if let Some(doc) = ctx.active_doc_mut() {
                let sample_all = desc
                    .as_ref()
                    .and_then(|d| d.get_bool("sampleAllLayers"))
                    .unwrap_or(false);
                let src_surf = if sample_all {
                    composite_document(doc).map_err(|e| e.to_string())?
                } else if let Some(lid) = doc.active_layer_id {
                    if let Some(layer) = doc.layer(lid) {
                        match &layer.content {
                            LayerContent::Raster(s) => (**s).clone(),
                            LayerContent::SmartObject(so) => so
                                .raster_cache
                                .as_deref()
                                .cloned()
                                .unwrap_or_else(|| rasterize_single_layer(doc, layer)),
                            _ => rasterize_single_layer(doc, layer),
                        }
                    } else {
                        composite_document(doc).map_err(|e| e.to_string())?
                    }
                } else {
                    composite_document(doc).map_err(|e| e.to_string())?
                };
                // Downscale large images to <= 1280 px for fast AI subject inference, then upsample mask
                let (w, h) = (doc.width, doc.height);
                let max_d = src_surf.width().max(src_surf.height());
                let work = if max_d > 1280 {
                    let s = 1280.0 / max_d as f64;
                    let nw = ((src_surf.width() as f64 * s).round() as u32).max(16);
                    let nh = ((src_surf.height() as f64 * s).round() as u32).max(16);
                    resize(&src_surf, nw, nh, ResamplingMethod::Bilinear)
                        .unwrap_or_else(|_| src_surf.clone())
                } else {
                    src_surf
                };
                let mask_surf = russet_ai::local_ai::segment_subject(&work, 36.0, 1.0);
                let full_mask = if mask_surf.width() != w || mask_surf.height() != h {
                    resize(&mask_surf, w, h, ResamplingMethod::Bilinear).unwrap_or(mask_surf)
                } else {
                    mask_surf
                };
                let cov: Vec<u8> = full_mask.bytes().chunks_exact(4).map(|p| p[0]).collect();
                let mut sel = SelectionMask {
                    width: w,
                    height: h,
                    coverage: cov,
                };
                // Guarantee non-empty subject selection if backdrop was uniform
                if selection_bounds(&sel).is_none() {
                    sel = SelectionMask::rect(w, h, w / 8, h / 8, (w * 3) / 4, (h * 3) / 4);
                }
                doc.selection = Some(Arc::new(sel));
                doc.revision += 1;
                ctx.actions_executed += 1;
            }
            return Ok(());
        }
        let step = AtnStep {
            expanded: false,
            enabled: true,
            with_dialog: false,
            dialog_options: 0,
            event_id: ev.clone(),
            display_name: ev.clone(),
            descriptor: desc.or_else(|| {
                Some(PsDescriptor {
                    name: String::new(),
                    class_id: ev,
                    fields: BTreeMap::new(),
                })
            }),
        };
        let action = AtnAction {
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: false,
            name: "ExtendScript Action".into(),
            steps: vec![step],
        };
        if let Some(doc) = ctx.active_doc_mut() {
            let _report = play_atn_action(doc, &action);
            ctx.actions_executed += 1;
        }
        Ok(())
    }

    fn get_property(
        &self,
        obj: &JsVal,
        prop: &str,
        ctx: &ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        match obj {
            JsVal::Num(n) if prop == "value" => Ok(JsVal::Num(*n)),
            JsVal::Str(s) if prop == "length" => Ok(JsVal::Num(s.chars().count() as f64)),
            JsVal::Array(a) if prop == "length" => Ok(JsVal::Num(a.len() as f64)),
            JsVal::Object(m) => Ok(m.get(prop).cloned().unwrap_or(JsVal::Undefined)),
            JsVal::HostRef(kind) => self.get_host_property(kind, prop, ctx),
            _ => Ok(JsVal::Undefined),
        }
    }

    fn get_index(
        &self,
        obj: &JsVal,
        idx: &JsVal,
        ctx: &ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        match obj {
            JsVal::Num(n) if idx.to_display_string() == "value" => Ok(JsVal::Num(*n)),
            JsVal::Array(a) => {
                if let JsVal::Str(ref s) = idx {
                    if s == "length" {
                        return Ok(JsVal::Num(a.len() as f64));
                    }
                }
                let i = idx.as_num() as isize;
                if i >= 0 && (i as usize) < a.len() {
                    Ok(a[i as usize].clone())
                } else {
                    Ok(JsVal::Undefined)
                }
            }
            JsVal::Object(m) => Ok(m
                .get(&idx.to_display_string())
                .cloned()
                .unwrap_or(JsVal::Undefined)),
            JsVal::HostRef(HostKind::Documents) => {
                if let JsVal::Str(ref s) = idx {
                    if s.parse::<usize>().is_err() {
                        return self.get_host_property(&HostKind::Documents, s, ctx);
                    }
                }
                let i = idx.as_num() as usize;
                if i < ctx.documents.len() {
                    Ok(JsVal::HostRef(HostKind::Document(i)))
                } else {
                    Ok(JsVal::Undefined)
                }
            }
            JsVal::HostRef(HostKind::ArtLayers(didx)) => {
                if let JsVal::Str(ref s) = idx {
                    if s.parse::<usize>().is_err() {
                        return self.get_host_property(&HostKind::ArtLayers(*didx), s, ctx);
                    }
                }
                let i = idx.as_num() as usize;
                if let Some(doc) = ctx.documents.get(*didx) {
                    let rev_i = doc.layers.len().checked_sub(1 + i);
                    if let Some(ri) = rev_i {
                        return Ok(JsVal::HostRef(HostKind::ArtLayer(*didx, doc.layers[ri].id)));
                    }
                }
                Ok(JsVal::Undefined)
            }
            JsVal::HostRef(kind) => self.get_host_property(kind, &idx.to_display_string(), ctx),
            _ => Ok(JsVal::Undefined),
        }
    }

    fn get_host_property(
        &self,
        kind: &HostKind,
        prop: &str,
        ctx: &ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        Ok(match kind {
            HostKind::App => match prop {
                "name" => JsVal::Str("Russet (Adobe Photoshop 27.2.0 Compatible)".into()),
                "version" => JsVal::Str("27.2.0".into()),
                "documents" => JsVal::HostRef(HostKind::Documents),
                "activeDocument" => {
                    if ctx.documents.is_empty() {
                        JsVal::Null
                    } else {
                        JsVal::HostRef(HostKind::Document(
                            ctx.active_doc_idx.min(ctx.documents.len() - 1),
                        ))
                    }
                }
                "foregroundColor" => JsVal::HostRef(HostKind::AppColor(true)),
                "backgroundColor" => JsVal::HostRef(HostKind::AppColor(false)),
                "preferences" => JsVal::HostRef(HostKind::AppPreferences),
                _ => JsVal::Undefined,
            },
            HostKind::AppPreferences => match prop {
                "rulerUnits" => JsVal::Num(self.ruler_units),
                _ => JsVal::Undefined,
            },
            HostKind::AppColor(is_fg) => match prop {
                "rgb" => JsVal::HostRef(HostKind::AppColorRgb(*is_fg)),
                _ => JsVal::Undefined,
            },
            HostKind::AppColorRgb(is_fg) => {
                let rgb = if *is_fg { ctx.fg_rgb } else { ctx.bg_rgb };
                match prop {
                    "red" => JsVal::Num(rgb[0] as f64),
                    "green" => JsVal::Num(rgb[1] as f64),
                    "blue" => JsVal::Num(rgb[2] as f64),
                    "hexValue" => JsVal::Str(format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])),
                    _ => JsVal::Undefined,
                }
            }
            HostKind::Dollar => match prop {
                "version" => JsVal::Str("4.5.6".into()),
                "os" => JsVal::Str(std::env::consts::OS.into()),
                "hiresTimer" => {
                    let now = std::time::Instant::now();
                    let us = now.duration_since(self.hires_timer_last.get()).as_micros() as f64;
                    self.hires_timer_last.set(now);
                    JsVal::Num(us)
                }
                "fileName" => JsVal::Str(
                    ctx.script_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
                _ => JsVal::Undefined,
            },
            HostKind::Math => match prop {
                "PI" => JsVal::Num(std::f64::consts::PI),
                "E" => JsVal::Num(std::f64::consts::E),
                _ => JsVal::Undefined,
            },
            HostKind::Documents => match prop {
                "length" => JsVal::Num(ctx.documents.len() as f64),
                _ => JsVal::Undefined,
            },
            HostKind::Document(didx) => {
                let Some(doc) = ctx.documents.get(*didx) else {
                    return Ok(JsVal::Undefined);
                };
                match prop {
                    "name" => JsVal::Str(doc.name.clone()),
                    "width" => JsVal::Num(doc.width as f64),
                    "height" => JsVal::Num(doc.height as f64),
                    "resolution" => JsVal::Num(doc.dpi as f64),
                    "artLayers" | "layers" => JsVal::HostRef(HostKind::ArtLayers(*didx)),
                    "activeLayer" => {
                        let lid = doc
                            .active_layer_id
                            .or_else(|| doc.layers.last().map(|l| l.id))
                            .unwrap_or(LayerId(1));
                        JsVal::HostRef(HostKind::ArtLayer(*didx, lid))
                    }
                    "selection" => JsVal::HostRef(HostKind::Selection(*didx)),
                    "activeHistoryState" => {
                        let tok = self.doc_history_token.get(didx).copied().unwrap_or(0);
                        JsVal::Num(tok as f64)
                    }
                    _ => JsVal::Undefined,
                }
            }
            HostKind::Selection(didx) => match prop {
                "bounds" => {
                    let bounds = ctx
                        .documents
                        .get(*didx)
                        .and_then(|d| d.selection.as_deref())
                        .and_then(selection_bounds);
                    if let Some((x0, y0, x1, y1)) = bounds {
                        JsVal::Array(vec![
                            JsVal::Num(x0 as f64),
                            JsVal::Num(y0 as f64),
                            JsVal::Num(x1 as f64),
                            JsVal::Num(y1 as f64),
                        ])
                    } else {
                        return Err("No selection".into());
                    }
                }
                _ => JsVal::Undefined,
            },
            HostKind::ArtLayers(didx) => match prop {
                "length" => JsVal::Num(
                    ctx.documents
                        .get(*didx)
                        .map(|d| d.layers.len() as f64)
                        .unwrap_or(0.0),
                ),
                _ => JsVal::Undefined,
            },
            HostKind::ArtLayer(didx, lid) => {
                let Some(layer) = ctx.documents.get(*didx).and_then(|d| d.layer(*lid)) else {
                    return Ok(JsVal::Undefined);
                };
                match prop {
                    "name" => JsVal::Str(layer.name.clone()),
                    "visible" => JsVal::Bool(layer.visible),
                    "opacity" => JsVal::Num((layer.opacity * 100.0) as f64),
                    "fillOpacity" => JsVal::Num((layer.blending.fill_opacity * 100.0) as f64),
                    "blendMode" => JsVal::Str(format!("{:?}", layer.blend_mode).to_uppercase()),
                    "isBackgroundLayer" => JsVal::Bool(layer.is_background),
                    _ => JsVal::Undefined,
                }
            }
            HostKind::UxpPhotoshop => match prop {
                "app" => JsVal::HostRef(HostKind::App),
                "action" => JsVal::HostRef(HostKind::UxpAction),
                "core" => JsVal::HostRef(HostKind::UxpCore),
                "imaging" => JsVal::HostRef(HostKind::UxpImaging),
                _ => JsVal::Undefined,
            },
            HostKind::UxpModule => match prop {
                "storage" => JsVal::HostRef(HostKind::UxpStorage),
                _ => JsVal::Undefined,
            },
            HostKind::UxpStorage => match prop {
                "localFileSystem" => JsVal::HostRef(HostKind::UxpLocalFileSystem),
                _ => JsVal::Undefined,
            },
            HostKind::UxpFolder(ref p) | HostKind::UxpFile(ref p) => match prop {
                "nativePath" | "name" => JsVal::Str(p.clone()),
                "isFolder" => JsVal::Bool(matches!(kind, HostKind::UxpFolder(_))),
                "isFile" => JsVal::Bool(matches!(kind, HostKind::UxpFile(_))),
                _ => JsVal::Undefined,
            },
            HostKind::FolderClass => {
                let home = std::env::var_os("HOME")
                    .or_else(|| std::env::var_os("USERPROFILE"))
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/"));
                match prop {
                    "desktop" => JsVal::HostRef(HostKind::FolderObj(
                        home.join("Desktop").to_string_lossy().into_owned(),
                    )),
                    "myDocuments" => JsVal::HostRef(HostKind::FolderObj(
                        home.join("Documents").to_string_lossy().into_owned(),
                    )),
                    "temp" => JsVal::HostRef(HostKind::FolderObj(
                        std::env::temp_dir().to_string_lossy().into_owned(),
                    )),
                    "current" => JsVal::HostRef(HostKind::FolderObj(
                        ctx.script_path
                            .as_deref()
                            .and_then(|p| p.parent())
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| {
                                std::env::current_dir()
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .unwrap_or_else(|_| ".".into())
                            }),
                    )),
                    _ => JsVal::Undefined,
                }
            }
            HostKind::FileObj(fid) => {
                if let Some(fh) = self.files.get(*fid) {
                    let full = fh.path.to_string_lossy().into_owned();
                    let name = fh
                        .path
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let parent = fh
                        .path
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "/".into());
                    match prop {
                        "fsName" | "fullName" => JsVal::Str(full),
                        "name" | "displayName" => JsVal::Str(name),
                        "path" => JsVal::Str(parent),
                        "parent" => JsVal::HostRef(HostKind::FolderObj(parent)),
                        "exists" => JsVal::Bool(fh.path.exists()),
                        "length" => JsVal::Num(
                            std::fs::metadata(&fh.path)
                                .map(|m| m.len() as f64)
                                .unwrap_or(0.0),
                        ),
                        "eof" => JsVal::Bool(!fh.is_open || fh.cursor >= fh.lines.len()),
                        "encoding" => JsVal::Str("UTF-8".into()),
                        _ => JsVal::Undefined,
                    }
                } else {
                    JsVal::Undefined
                }
            }
            HostKind::FolderObj(ref p) => {
                let pb = PathBuf::from(p);
                let name = pb
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.clone());
                match prop {
                    "fsName" | "fullName" => JsVal::Str(p.clone()),
                    "name" | "displayName" => JsVal::Str(name),
                    "exists" => JsVal::Bool(pb.is_dir()),
                    _ => JsVal::Undefined,
                }
            }
            HostKind::ScriptUiWindow(wid) => match prop {
                "text" => JsVal::Str(
                    self.script_ui_windows
                        .get(*wid)
                        .map(|w| w.title.clone())
                        .unwrap_or_default(),
                ),
                _ => JsVal::Undefined,
            },
            HostKind::ScriptUiControl(wid, cid) => {
                if let Some(c) = self
                    .script_ui_windows
                    .get(*wid)
                    .and_then(|w| w.controls.get(*cid))
                {
                    match prop {
                        "type" => JsVal::Str(c.kind.clone()),
                        "text" => JsVal::Str(c.text.clone()),
                        "value" => {
                            if c.kind == "checkbox" || c.kind == "radiobutton" {
                                JsVal::Bool(c.bool_value)
                            } else {
                                JsVal::Num(c.value)
                            }
                        }
                        "selection" => {
                            let mut sel = BTreeMap::new();
                            let txt = c.items.get(c.selected_index).cloned().unwrap_or_default();
                            sel.insert("index".into(), JsVal::Num(c.selected_index as f64));
                            sel.insert("text".into(), JsVal::Str(txt));
                            JsVal::Object(sel)
                        }
                        _ => JsVal::Undefined,
                    }
                } else {
                    JsVal::Undefined
                }
            }
            _ => JsVal::Undefined,
        })
    }

    fn set_host_property(
        &mut self,
        kind: HostKind,
        prop: &str,
        val: JsVal,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<(), String> {
        match kind {
            HostKind::App => match prop {
                "foregroundColor" => {
                    ctx.fg_rgb = extract_rgb(&val, ctx.fg_rgb);
                }
                "backgroundColor" => {
                    ctx.bg_rgb = extract_rgb(&val, ctx.bg_rgb);
                }
                "activeDocument" => {
                    if let JsVal::HostRef(HostKind::Document(i)) = val {
                        ctx.active_doc_idx = i;
                    }
                }
                _ => {}
            },
            HostKind::AppPreferences => {
                if prop == "rulerUnits" {
                    self.ruler_units = val.as_num();
                }
            }
            HostKind::AppColorRgb(is_fg) => {
                let target = if is_fg {
                    &mut ctx.fg_rgb
                } else {
                    &mut ctx.bg_rgb
                };
                match prop {
                    "red" => target[0] = val.as_num().clamp(0.0, 255.0) as u8,
                    "green" => target[1] = val.as_num().clamp(0.0, 255.0) as u8,
                    "blue" => target[2] = val.as_num().clamp(0.0, 255.0) as u8,
                    "hexValue" => {
                        let hex = val.to_display_string();
                        let h = hex.trim().trim_start_matches('#');
                        if h.len() == 6 {
                            if let (Ok(r), Ok(g), Ok(b)) = (
                                u8::from_str_radix(&h[0..2], 16),
                                u8::from_str_radix(&h[2..4], 16),
                                u8::from_str_radix(&h[4..6], 16),
                            ) {
                                *target = [r, g, b];
                            }
                        }
                    }
                    _ => {}
                }
            }
            HostKind::Document(didx) => {
                if let Some(doc) = ctx.documents.get_mut(didx) {
                    match prop {
                        "name" => doc.name = val.to_display_string(),
                        "activeLayer" => {
                            if let JsVal::HostRef(HostKind::ArtLayer(_, lid)) = val {
                                doc.active_layer_id = Some(lid);
                            }
                        }
                        "activeHistoryState" => {
                            let tok = val.as_num().max(0.0) as usize;
                            if let Some(saved_sel) = self.history_states.get(tok) {
                                doc.selection = saved_sel.clone();
                                self.doc_history_token.insert(didx, tok);
                                doc.revision += 1;
                            }
                        }
                        _ => {}
                    }
                }
            }
            HostKind::ArtLayer(didx, lid) => {
                if let Some(doc) = ctx.documents.get_mut(didx) {
                    if let Some(layer) = doc.layer_mut(lid) {
                        match prop {
                            "name" => layer.name = val.to_display_string(),
                            "visible" => layer.visible = val.is_truthy(),
                            "opacity" => {
                                layer.opacity = (val.as_num() as f32 / 100.0).clamp(0.0, 1.0);
                            }
                            "fillOpacity" => {
                                layer.blending.fill_opacity =
                                    (val.as_num() as f32 / 100.0).clamp(0.0, 1.0);
                            }
                            "blendMode" => {
                                layer.blend_mode =
                                    parse_extendscript_blend_mode(&val.to_display_string());
                            }
                            _ => {}
                        }
                        doc.revision += 1;
                    }
                }
            }
            HostKind::ScriptUiControl(wid, cid) => {
                if let Some(c) = self
                    .script_ui_windows
                    .get_mut(wid)
                    .and_then(|w| w.controls.get_mut(cid))
                {
                    match prop {
                        "text" => c.text = val.to_display_string(),
                        "value" => {
                            if c.kind == "checkbox" || c.kind == "radiobutton" {
                                c.bool_value = val.is_truthy();
                            } else {
                                c.value = val.as_num();
                            }
                        }
                        "selection" => {
                            c.selected_index = val.as_num().max(0.0) as usize;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn call_method(
        &mut self,
        obj: JsVal,
        method: &str,
        args: Vec<JsVal>,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        match obj {
            JsVal::Str(s) => Ok(match method {
                "toLowerCase" => JsVal::Str(s.to_lowercase()),
                "toUpperCase" => JsVal::Str(s.to_uppercase()),
                "trim" => JsVal::Str(s.trim().to_string()),
                "split" => {
                    let sep = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_default();
                    JsVal::Array(s.split(&sep).map(|p| JsVal::Str(p.to_string())).collect())
                }
                "indexOf" => {
                    let sub = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_default();
                    JsVal::Num(s.find(&sub).map(|i| i as f64).unwrap_or(-1.0))
                }
                "slice" | "substring" => {
                    let chars: Vec<char> = s.chars().collect();
                    let start = args.first().map(|v| v.as_num() as usize).unwrap_or(0);
                    let end = args
                        .get(1)
                        .map(|v| v.as_num() as usize)
                        .unwrap_or(chars.len())
                        .min(chars.len());
                    JsVal::Str(chars[start.min(end)..end].iter().collect())
                }
                _ => JsVal::Undefined,
            }),
            JsVal::Array(a) => Ok(match method {
                "join" => {
                    let sep = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| ",".into());
                    JsVal::Str(
                        a.iter()
                            .map(|v| v.to_display_string())
                            .collect::<Vec<_>>()
                            .join(&sep),
                    )
                }
                "slice" => {
                    let start = args.first().map(|v| v.as_num() as usize).unwrap_or(0);
                    let end = args
                        .get(1)
                        .map(|v| v.as_num() as usize)
                        .unwrap_or(a.len())
                        .min(a.len());
                    JsVal::Array(a[start.min(end)..end].to_vec())
                }
                _ => JsVal::Undefined,
            }),
            JsVal::HostRef(HostKind::Dollar) => {
                if method == "writeln" || method == "write" {
                    let line = args
                        .iter()
                        .map(|v| v.to_display_string())
                        .collect::<Vec<_>>()
                        .join(" ");
                    ctx.stdout.push(line);
                    return Ok(JsVal::Undefined);
                }
                if method == "evalFile" {
                    let raw = self.extract_path_arg(args.first());
                    let base = ctx.script_path.as_deref().and_then(|p| p.parent());
                    let Some(resolved) = resolve_script_path(&raw, base, &[]) else {
                        return Err(format!("$.evalFile: file not found: {raw}"));
                    };
                    let src = std::fs::read_to_string(&resolved)
                        .map_err(|e| format!("$.evalFile read error ({raw}): {e}"))?;
                    let expanded = preprocess_includes(&src, resolved.parent())?;
                    let toks = tokenize(&expanded)?;
                    let mut p = Parser::new(toks);
                    let stmts = p.parse_program()?;
                    return self.eval_program(&stmts, ctx);
                }
                Ok(JsVal::Undefined)
            }
            JsVal::HostRef(HostKind::Math) => {
                let a = args.first().map(|v| v.as_num()).unwrap_or(0.0);
                let b = args.get(1).map(|v| v.as_num()).unwrap_or(0.0);
                Ok(JsVal::Num(match method {
                    "abs" => a.abs(),
                    "floor" => a.floor(),
                    "ceil" => a.ceil(),
                    "round" => a.round(),
                    "sqrt" => a.sqrt(),
                    "pow" => a.powf(b),
                    "min" => args
                        .iter()
                        .map(|v| v.as_num())
                        .fold(f64::INFINITY, f64::min),
                    "max" => args
                        .iter()
                        .map(|v| v.as_num())
                        .fold(f64::NEG_INFINITY, f64::max),
                    "sin" => a.sin(),
                    "cos" => a.cos(),
                    "tan" => a.tan(),
                    "atan2" => a.atan2(b),
                    _ => 0.0,
                }))
            }
            JsVal::HostRef(HostKind::Json) => match method {
                "stringify" => {
                    let j = args
                        .first()
                        .map(|v| v.to_json())
                        .unwrap_or(serde_json::Value::Null);
                    Ok(JsVal::Str(j.to_string()))
                }
                "parse" => {
                    let s = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "null".into());
                    let j: serde_json::Value =
                        serde_json::from_str(&s).map_err(|e| format!("JSON.parse: {e}"))?;
                    Ok(JsVal::from_json(&j))
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::App) => match method {
                "charIDToTypeID" | "stringIDToTypeID" | "typeIDToCharID" | "typeIDToStringID"
                | "executeAction" => Ok(self
                    .try_call_global_builtin(method, &args, ctx)?
                    .unwrap_or(JsVal::Undefined)),
                "open" => {
                    let p_str = self.extract_path_arg(args.first());
                    let doc = russet_io::open_document(Path::new(&p_str))
                        .map_err(|e| format!("app.open({p_str}) failed: {e}"))?;
                    ctx.documents.push(doc);
                    let idx = ctx.documents.len() - 1;
                    ctx.active_doc_idx = idx;
                    ctx.actions_executed += 1;
                    Ok(JsVal::HostRef(HostKind::Document(idx)))
                }
                "refresh" | "purge" | "beep" => Ok(JsVal::Undefined),
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::Documents) => match method {
                "add" => {
                    let w = args
                        .first()
                        .map(|v| v.as_num().round().max(1.0) as u32)
                        .unwrap_or(512);
                    let h = args
                        .get(1)
                        .map(|v| v.as_num().round().max(1.0) as u32)
                        .unwrap_or(512);
                    let res = args.get(2).map(|v| v.as_num().max(1.0)).unwrap_or(72.0);
                    let name = args
                        .get(3)
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| format!("Untitled-{}", ctx.documents.len() + 1));
                    let mut doc = Document::new(name, w, h);
                    doc.dpi = res as f32;
                    let surf = Surface::filled(w, h, [255, 255, 255, 255]);
                    let mut bg = Layer::with_id(
                        doc.alloc_layer_id(),
                        "Background",
                        LayerContent::Raster(Arc::new(surf)),
                    );
                    bg.is_background = true;
                    doc.active_layer_id = Some(bg.id);
                    doc.layers.push(bg);
                    ctx.documents.push(doc);
                    let idx = ctx.documents.len() - 1;
                    ctx.active_doc_idx = idx;
                    Ok(JsVal::HostRef(HostKind::Document(idx)))
                }
                "getByName" => {
                    let target = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_default();
                    if let Some(pos) = ctx.documents.iter().position(|d| d.name == target) {
                        Ok(JsVal::HostRef(HostKind::Document(pos)))
                    } else {
                        Ok(JsVal::Null)
                    }
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::Document(didx)) => {
                self.call_document_method(didx, method, args, ctx)
            }
            JsVal::HostRef(HostKind::ArtLayers(didx)) => match method {
                "add" => {
                    if let Some(doc) = ctx.documents.get_mut(didx) {
                        let lid = doc.alloc_layer_id();
                        let name = format!("Layer {}", doc.layers.len() + 1);
                        let surf = Surface::new_with_depth(
                            doc.width,
                            doc.height,
                            doc.depth,
                            russet_core::ColorEncoding::SRgb,
                        );
                        let layer = Layer::with_id(lid, name, LayerContent::Raster(Arc::new(surf)));
                        doc.layers.push(layer);
                        doc.active_layer_id = Some(lid);
                        doc.revision += 1;
                        return Ok(JsVal::HostRef(HostKind::ArtLayer(didx, lid)));
                    }
                    Ok(JsVal::Undefined)
                }
                "getByName" => {
                    let target = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_default();
                    if let Some(doc) = ctx.documents.get(didx) {
                        if let Some(l) = doc.layers.iter().find(|l| l.name == target) {
                            return Ok(JsVal::HostRef(HostKind::ArtLayer(didx, l.id)));
                        }
                    }
                    Ok(JsVal::Null)
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::ArtLayer(didx, lid)) => {
                self.call_layer_method(didx, lid, method, args, ctx)
            }
            JsVal::HostRef(HostKind::Selection(didx)) => {
                self.call_selection_method(didx, method, args, ctx)
            }
            JsVal::HostRef(HostKind::ActionDescriptor(idx)) => {
                self.call_action_descriptor_method(idx, method, args, ctx)
            }
            JsVal::HostRef(HostKind::ActionReference(idx)) => {
                self.call_action_reference_method(idx, method, args, ctx)
            }
            JsVal::HostRef(HostKind::ActionList(idx)) => {
                self.call_action_list_method(idx, method, args, ctx)
            }
            JsVal::HostRef(HostKind::UxpCore) => {
                if method == "executeAsModal" {
                    if let Some(JsVal::Function(params, body)) = args.into_iter().next() {
                        return self.call_user_fn(&params, &body, vec![], ctx);
                    }
                }
                Ok(JsVal::Undefined)
            }
            JsVal::HostRef(HostKind::UxpAction) => {
                if method == "batchPlay" {
                    return self.exec_uxp_batch_play(args, ctx);
                }
                Ok(JsVal::Undefined)
            }
            JsVal::HostRef(HostKind::UxpImaging) => match method {
                "getPixels" => {
                    if let Some(doc) = ctx.documents.get(ctx.active_doc_idx) {
                        if let Ok(surf) = composite_document(doc) {
                            let mut m = BTreeMap::new();
                            m.insert("width".into(), JsVal::Num(surf.width() as f64));
                            m.insert("height".into(), JsVal::Num(surf.height() as f64));
                            m.insert("components".into(), JsVal::Num(4.0));
                            m.insert("byteLength".into(), JsVal::Num(surf.bytes().len() as f64));
                            let mut outer = BTreeMap::new();
                            outer.insert("imageData".into(), JsVal::Object(m));
                            return Ok(JsVal::Object(outer));
                        }
                    }
                    Ok(JsVal::Null)
                }
                "putPixels" => {
                    if let Some(doc) = ctx.documents.get_mut(ctx.active_doc_idx) {
                        doc.revision += 1;
                    }
                    Ok(JsVal::Undefined)
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::UxpLocalFileSystem) => match method {
                "getTemporaryFolder" | "getDataFolder" => {
                    let p = std::env::temp_dir().to_string_lossy().into_owned();
                    Ok(JsVal::HostRef(HostKind::UxpFolder(p)))
                }
                "getEntryWithUrl" => {
                    let u = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_default()
                        .trim_start_matches("file://")
                        .to_string();
                    if std::path::Path::new(&u).is_dir() {
                        Ok(JsVal::HostRef(HostKind::UxpFolder(u)))
                    } else {
                        Ok(JsVal::HostRef(HostKind::UxpFile(u)))
                    }
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::UxpFolder(dir)) => match method {
                "createFile" | "getEntry" => {
                    let name = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "untitled.txt".into());
                    let full = std::path::Path::new(&dir).join(name);
                    Ok(JsVal::HostRef(HostKind::UxpFile(
                        full.to_string_lossy().into_owned(),
                    )))
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::UxpFile(path)) => match method {
                "write" => {
                    let content = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_default();
                    let _ = std::fs::write(&path, content.as_bytes());
                    Ok(JsVal::Undefined)
                }
                "read" => {
                    let s = std::fs::read_to_string(&path).unwrap_or_default();
                    Ok(JsVal::Str(s))
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::FileClass) => match method {
                "openDialog" => {
                    let prompt = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "Open File".into());
                    let multi = args.get(2).map(|v| v.is_truthy()).unwrap_or(false);
                    if let Some(paths) = ctx
                        .host
                        .as_ref()
                        .and_then(|h| h.on_open_file_dialog(&prompt, multi))
                    {
                        if multi {
                            let arr: Vec<JsVal> = paths
                                .into_iter()
                                .map(|p| {
                                    let id = self.files.len();
                                    self.files.push(OpenFileHandle {
                                        path: PathBuf::from(p),
                                        mode: String::new(),
                                        lines: Vec::new(),
                                        cursor: 0,
                                        out_buf: String::new(),
                                        is_open: false,
                                    });
                                    JsVal::HostRef(HostKind::FileObj(id))
                                })
                                .collect();
                            return Ok(JsVal::Array(arr));
                        } else if let Some(first) = paths.into_iter().next() {
                            let id = self.files.len();
                            self.files.push(OpenFileHandle {
                                path: PathBuf::from(first),
                                mode: String::new(),
                                lines: Vec::new(),
                                cursor: 0,
                                out_buf: String::new(),
                                is_open: false,
                            });
                            return Ok(JsVal::HostRef(HostKind::FileObj(id)));
                        }
                    }
                    Ok(JsVal::Null)
                }
                "saveDialog" => {
                    let prompt = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "Save File".into());
                    if let Some(p) = ctx
                        .host
                        .as_ref()
                        .and_then(|h| h.on_save_file_dialog(&prompt))
                    {
                        let id = self.files.len();
                        self.files.push(OpenFileHandle {
                            path: PathBuf::from(p),
                            mode: String::new(),
                            lines: Vec::new(),
                            cursor: 0,
                            out_buf: String::new(),
                            is_open: false,
                        });
                        return Ok(JsVal::HostRef(HostKind::FileObj(id)));
                    }
                    Ok(JsVal::Null)
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::FolderClass) => match method {
                "selectDialog" => {
                    let prompt = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "Select Folder".into());
                    if let Some(p) = ctx
                        .host
                        .as_ref()
                        .and_then(|h| h.on_select_folder_dialog(&prompt))
                    {
                        return Ok(JsVal::HostRef(HostKind::FolderObj(p)));
                    }
                    Ok(JsVal::Null)
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::FileObj(fid)) => {
                let Some(fh) = self.files.get_mut(fid) else {
                    return Ok(JsVal::Undefined);
                };
                match method {
                    "open" => {
                        let mode = args
                            .first()
                            .map(|v| v.to_display_string().to_ascii_lowercase())
                            .unwrap_or_else(|| "r".into());
                        if mode.starts_with('r') {
                            match std::fs::read_to_string(&fh.path) {
                                Ok(txt) => {
                                    fh.lines = txt.lines().map(|s| s.to_string()).collect();
                                    fh.cursor = 0;
                                    fh.mode = mode;
                                    fh.is_open = true;
                                    Ok(JsVal::Bool(true))
                                }
                                Err(_) => Ok(JsVal::Bool(false)),
                            }
                        } else if mode.starts_with('a') {
                            fh.out_buf = std::fs::read_to_string(&fh.path).unwrap_or_default();
                            fh.mode = mode;
                            fh.is_open = true;
                            Ok(JsVal::Bool(true))
                        } else {
                            fh.out_buf.clear();
                            fh.mode = mode;
                            fh.is_open = true;
                            Ok(JsVal::Bool(true))
                        }
                    }
                    "read" => {
                        if fh.is_open && fh.cursor < fh.lines.len() {
                            let rest = fh.lines[fh.cursor..].join("\n");
                            fh.cursor = fh.lines.len();
                            Ok(JsVal::Str(rest))
                        } else {
                            Ok(JsVal::Str(String::new()))
                        }
                    }
                    "readln" => {
                        if fh.is_open && fh.cursor < fh.lines.len() {
                            let l = fh.lines[fh.cursor].clone();
                            fh.cursor += 1;
                            Ok(JsVal::Str(l))
                        } else {
                            Ok(JsVal::Str(String::new()))
                        }
                    }
                    "write" => {
                        let s = args
                            .first()
                            .map(|v| v.to_display_string())
                            .unwrap_or_default();
                        fh.out_buf.push_str(&s);
                        Ok(JsVal::Bool(true))
                    }
                    "writeln" => {
                        let s = args
                            .first()
                            .map(|v| v.to_display_string())
                            .unwrap_or_default();
                        fh.out_buf.push_str(&s);
                        fh.out_buf.push('\n');
                        Ok(JsVal::Bool(true))
                    }
                    "close" => {
                        let ok = if fh.is_open
                            && (fh.mode.starts_with('w') || fh.mode.starts_with('a'))
                        {
                            if let Some(parent) = fh.path.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            std::fs::write(&fh.path, fh.out_buf.as_bytes()).is_ok()
                        } else {
                            fh.is_open
                        };
                        fh.is_open = false;
                        Ok(JsVal::Bool(ok))
                    }
                    "remove" => Ok(JsVal::Bool(std::fs::remove_file(&fh.path).is_ok())),
                    "copy" => {
                        let dst = self.extract_path_arg(args.first());
                        let src = self.files[fid].path.clone();
                        Ok(JsVal::Bool(std::fs::copy(&src, Path::new(&dst)).is_ok()))
                    }
                    _ => Ok(JsVal::Undefined),
                }
            }
            JsVal::HostRef(HostKind::FolderObj(path)) => match method {
                "create" => Ok(JsVal::Bool(
                    std::fs::create_dir_all(Path::new(&path)).is_ok(),
                )),
                "getFiles" => {
                    let mask = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "*".into());
                    let mut entries: Vec<(String, bool)> = std::fs::read_dir(Path::new(&path))
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter_map(|e| {
                            let name = e.file_name().to_string_lossy().into_owned();
                            if name.starts_with('.') || !glob_matches(&name, &mask) {
                                return None;
                            }
                            let is_dir = e.path().is_dir();
                            Some((e.path().to_string_lossy().into_owned(), is_dir))
                        })
                        .collect();
                    entries.sort_by(|a, b| a.0.cmp(&b.0));
                    let arr: Vec<JsVal> = entries
                        .into_iter()
                        .map(|(ep, is_dir)| {
                            if is_dir {
                                JsVal::HostRef(HostKind::FolderObj(ep))
                            } else {
                                let id = self.files.len();
                                self.files.push(OpenFileHandle {
                                    path: PathBuf::from(ep),
                                    mode: String::new(),
                                    lines: Vec::new(),
                                    cursor: 0,
                                    out_buf: String::new(),
                                    is_open: false,
                                });
                                JsVal::HostRef(HostKind::FileObj(id))
                            }
                        })
                        .collect();
                    Ok(JsVal::Array(arr))
                }
                "selectDlg" => {
                    let prompt = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| "Select Folder".into());
                    if let Some(p) = ctx
                        .host
                        .as_ref()
                        .and_then(|h| h.on_select_folder_dialog(&prompt))
                    {
                        return Ok(JsVal::HostRef(HostKind::FolderObj(p)));
                    }
                    Ok(JsVal::Null)
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::ScriptUiWindow(wid)) => match method {
                "add" => Ok(self.add_script_ui_control(wid, None, &args)),
                "show" => {
                    let code = if let Some(ref host) = ctx.host {
                        if let Some((title, widgets)) = self
                            .script_ui_windows
                            .get(wid)
                            .map(|w| (w.title.clone(), w.export_widgets()))
                        {
                            let res = host.on_show_script_ui(&title, &widgets);
                            if let Some(win) = self.script_ui_windows.get_mut(wid) {
                                win.apply_result(&res);
                            }
                            res.code as f64
                        } else {
                            1.0
                        }
                    } else {
                        1.0
                    };
                    Ok(JsVal::Num(code))
                }
                "close" | "center" => Ok(JsVal::Undefined),
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::DateClass) => match method {
                "now" => {
                    let ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs_f64() * 1000.0)
                        .unwrap_or(0.0);
                    Ok(JsVal::Num(ms))
                }
                _ => Ok(JsVal::Undefined),
            },
            JsVal::Num(n) => match method {
                "toFixed" => {
                    let prec = args
                        .first()
                        .map(|v| v.as_num().round().clamp(0.0, 20.0) as usize)
                        .unwrap_or(0);
                    Ok(JsVal::Str(format!("{n:.prec$}")))
                }
                "toString" => Ok(JsVal::Str(JsVal::Num(n).to_display_string())),
                "valueOf" => Ok(JsVal::Num(n)),
                _ => Ok(JsVal::Undefined),
            },
            JsVal::Object(ref m) => match method {
                "getTime" | "valueOf" => {
                    if let Some(ms) = m.get("__date_ms") {
                        Ok(ms.clone())
                    } else if let Some(val) = m.get("value") {
                        Ok(val.clone())
                    } else {
                        Ok(JsVal::Num(0.0))
                    }
                }
                "toString" => Ok(JsVal::Str(JsVal::Object(m.clone()).to_display_string())),
                _ => Ok(JsVal::Undefined),
            },
            JsVal::HostRef(HostKind::ScriptUiControl(wid, cid)) => match method {
                "add" => Ok(self.add_script_ui_control(wid, Some(cid), &args)),
                _ => Ok(JsVal::Undefined),
            },
            _ => Ok(JsVal::Undefined),
        }
    }

    fn call_document_method(
        &mut self,
        didx: usize,
        method: &str,
        args: Vec<JsVal>,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        self.flush_gpu_batch(ctx, true);
        match method {
            "flatten" | "mergeVisibleLayers" => {
                if let Some(doc) = ctx.documents.get_mut(didx) {
                    if let Ok(flat) = composite_document(doc) {
                        let lid = doc.alloc_layer_id();
                        let mut bg =
                            Layer::with_id(lid, "Background", LayerContent::Raster(Arc::new(flat)));
                        bg.is_background = true;
                        doc.layers = vec![bg];
                        doc.active_layer_id = Some(lid);
                        doc.revision += 1;
                    }
                }
            }
            "resizeImage" => {
                if let Some(doc) = ctx.documents.get_mut(didx) {
                    let nw = args
                        .first()
                        .filter(|v| !matches!(v, JsVal::Null | JsVal::Undefined))
                        .map(|v| v.as_num().round().max(1.0) as u32);
                    let nh = args
                        .get(1)
                        .filter(|v| !matches!(v, JsVal::Null | JsVal::Undefined))
                        .map(|v| v.as_num().round().max(1.0) as u32);
                    let (tw, th) = match (nw, nh) {
                        (Some(w), Some(h)) => (w, h),
                        (Some(w), None) => (
                            w,
                            ((doc.height as f64 * w as f64) / doc.width.max(1) as f64)
                                .round()
                                .max(1.0) as u32,
                        ),
                        (None, Some(h)) => (
                            ((doc.width as f64 * h as f64) / doc.height.max(1) as f64)
                                .round()
                                .max(1.0) as u32,
                            h,
                        ),
                        (None, None) => (doc.width, doc.height),
                    };
                    if let Some(res) = args
                        .get(2)
                        .filter(|v| !matches!(v, JsVal::Null | JsVal::Undefined))
                    {
                        doc.dpi = res.as_num().max(1.0) as f32;
                    }
                    for layer in &mut doc.layers {
                        if let Some(surf) = layer.raster_surface() {
                            if let Ok(scaled) = resize(surf, tw, th, ResamplingMethod::Bicubic) {
                                layer.content = LayerContent::Raster(Arc::new(scaled));
                            }
                        }
                    }
                    doc.width = tw;
                    doc.height = th;
                    doc.selection = None;
                    doc.revision += 1;
                }
            }
            "resizeCanvas" => {
                if let Some(doc) = ctx.documents.get_mut(didx) {
                    let tw = args
                        .first()
                        .map(|v| v.as_num().round().max(1.0) as u32)
                        .unwrap_or(doc.width);
                    let th = args
                        .get(1)
                        .map(|v| v.as_num().round().max(1.0) as u32)
                        .unwrap_or(doc.height);
                    resize_canvas(doc, tw, th, 0.5, 0.5, ctx.bg_rgb);
                }
            }
            "crop" => {
                if let (Some(doc), Some(JsVal::Array(bounds))) =
                    (ctx.documents.get_mut(didx), args.first())
                {
                    if bounds.len() >= 4 {
                        let x0 = bounds[0].as_num().round().max(0.0) as u32;
                        let y0 = bounds[1].as_num().round().max(0.0) as u32;
                        let x1 = (bounds[2].as_num().round() as u32).min(doc.width);
                        let y1 = (bounds[3].as_num().round() as u32).min(doc.height);
                        let cw = x1.saturating_sub(x0).max(1);
                        let ch = y1.saturating_sub(y0).max(1);
                        for layer in &mut doc.layers {
                            if let Some(surf) = layer.raster_surface() {
                                let mut dst = Surface::new_with_depth(
                                    cw,
                                    ch,
                                    surf.depth(),
                                    surf.color_encoding(),
                                );
                                for y in 0..ch {
                                    for x in 0..cw {
                                        if x0 + x < surf.width() && y0 + y < surf.height() {
                                            dst.set_pixel(x, y, surf.get_pixel(x0 + x, y0 + y));
                                        }
                                    }
                                }
                                layer.content = LayerContent::Raster(Arc::new(dst));
                            }
                        }
                        doc.width = cw;
                        doc.height = ch;
                        doc.selection = None;
                        doc.revision += 1;
                    }
                }
            }
            "duplicate" => {
                if let Some(doc) = ctx.documents.get(didx).cloned() {
                    let mut dup = doc;
                    dup.name = args
                        .first()
                        .map(|v| v.to_display_string())
                        .unwrap_or_else(|| format!("{} copy", dup.name));
                    ctx.documents.push(dup);
                    let idx = ctx.documents.len() - 1;
                    return Ok(JsVal::HostRef(HostKind::Document(idx)));
                }
            }
            "saveAs" => {
                if let Some(doc) = ctx.documents.get(didx) {
                    let path_str = self.extract_path_arg(args.first());
                    if !path_str.is_empty() {
                        let p = Path::new(&path_str);
                        if let Some(parent) = p.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        russet_io::save_document(doc, p)
                            .map_err(|e| format!("doc.saveAs({path_str}) failed: {e}"))?;
                        ctx.actions_executed += 1;
                    }
                }
            }
            "close" if didx < ctx.documents.len() => {
                ctx.documents.remove(didx);
                if ctx.active_doc_idx >= ctx.documents.len() {
                    ctx.active_doc_idx = ctx.documents.len().saturating_sub(1);
                }
            }
            _ => {}
        }
        Ok(JsVal::Undefined)
    }

    fn call_layer_method(
        &mut self,
        didx: usize,
        lid: LayerId,
        method: &str,
        args: Vec<JsVal>,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        match method {
            "duplicate" => {
                if self
                    .pending_gpu_batch
                    .as_ref()
                    .is_some_and(|(pd, pl, _)| *pd == didx && *pl == lid)
                {
                    self.flush_gpu_batch(ctx, true);
                }
                let Some(doc) = ctx.documents.get_mut(didx) else {
                    return Ok(JsVal::Undefined);
                };
                if let Some(pos) = doc.layers.iter().position(|l| l.id == lid) {
                    let mut copy = doc.layers[pos].clone();
                    let new_id = doc.alloc_layer_id();
                    copy.id = new_id;
                    copy.name = format!("{} copy", copy.name);
                    copy.is_background = false;
                    doc.layers.insert(pos + 1, copy);
                    doc.active_layer_id = Some(new_id);
                    doc.revision += 1;
                    return Ok(JsVal::HostRef(HostKind::ArtLayer(didx, new_id)));
                }
                return Ok(JsVal::Undefined);
            }
            "remove" => {
                if self
                    .pending_gpu_batch
                    .as_ref()
                    .is_some_and(|(pd, pl, _)| *pd == didx && *pl == lid)
                {
                    // Execute all queued GPU kernels to completion, skipping dead CPU readback
                    // since this layer is being immediately deleted.
                    self.flush_gpu_batch(ctx, false);
                }
                let Some(doc) = ctx.documents.get_mut(didx) else {
                    return Ok(JsVal::Undefined);
                };
                if doc.layers.len() > 1 {
                    doc.layers.retain(|l| l.id != lid);
                    doc.active_layer_id = doc.layers.last().map(|l| l.id);
                    doc.revision += 1;
                }
                return Ok(JsVal::Undefined);
            }
            "translate" => {
                self.flush_gpu_batch(ctx, true);
                let Some(doc) = ctx.documents.get_mut(didx) else {
                    return Ok(JsVal::Undefined);
                };
                let dx = args.first().map(|v| v.as_num().round() as i32).unwrap_or(0);
                let dy = args.get(1).map(|v| v.as_num().round() as i32).unwrap_or(0);
                if let Some(l) = doc.layer_mut(lid) {
                    l.offset_x += dx;
                    l.offset_y += dy;
                    doc.revision += 1;
                }
                return Ok(JsVal::Undefined);
            }
            "rasterize" => {
                self.flush_gpu_batch(ctx, true);
                let Some(doc) = ctx.documents.get_mut(didx) else {
                    return Ok(JsVal::Undefined);
                };
                if let Some(layer_clone) = doc.layer(lid).cloned() {
                    match &layer_clone.content {
                        LayerContent::Raster(_) => {}
                        LayerContent::SmartObject(so)
                            if so.transform.is_identity() && so.smart_filters.is_empty() =>
                        {
                            if let Some(ref cache) = so.raster_cache {
                                if let Some(l) = doc.layer_mut(lid) {
                                    l.content = LayerContent::Raster(Arc::clone(cache));
                                    doc.revision += 1;
                                }
                            } else {
                                let surf = rasterize_single_layer(doc, &layer_clone);
                                if let Some(l) = doc.layer_mut(lid) {
                                    l.content = LayerContent::Raster(Arc::new(surf));
                                    l.offset_x = 0;
                                    l.offset_y = 0;
                                    doc.revision += 1;
                                }
                            }
                        }
                        _ => {
                            let surf = rasterize_single_layer(doc, &layer_clone);
                            if let Some(l) = doc.layer_mut(lid) {
                                l.content = LayerContent::Raster(Arc::new(surf));
                                l.offset_x = 0;
                                l.offset_y = 0;
                                doc.revision += 1;
                            }
                        }
                    }
                }
                return Ok(JsVal::Undefined);
            }
            _ => {}
        }

        // Try native Apple Silicon GPU-resident single-CommandBuffer batching first!
        let batch_op: Option<GpuBatchOp> = match method {
            "invert" => Some(GpuBatchOp::Invert),
            "desaturate" => Some(GpuBatchOp::Desaturate),
            "applyGaussianBlur" => Some(GpuBatchOp::GaussianBlur(
                args.first().map(|v| v.as_num()).unwrap_or(2.0).max(0.1),
            )),
            "applyUnSharpMask" => Some(GpuBatchOp::UnsharpMask {
                amount: args.first().map(|v| v.as_num()).unwrap_or(100.0),
                radius: args.get(1).map(|v| v.as_num()).unwrap_or(1.5).max(0.1),
                threshold: args
                    .get(2)
                    .map(|v| v.as_num().round().clamp(0.0, 255.0) as u8)
                    .unwrap_or(0),
            }),
            "applyMotionBlur" => Some(GpuBatchOp::MotionBlur {
                angle: args.first().map(|v| v.as_num()).unwrap_or(0.0),
                distance: args.get(1).map(|v| v.as_num()).unwrap_or(10.0).max(1.0),
            }),
            "applyMedianNoise" => Some(GpuBatchOp::Median(
                args.first()
                    .map(|v| v.as_num().round().max(1.0) as usize)
                    .unwrap_or(2),
            )),
            "applySharpen" => Some(GpuBatchOp::Sharpen3x3),
            "applySharpenMore" => Some(GpuBatchOp::SharpenMore3x3),
            "applyHighPass" => Some(GpuBatchOp::HighPass(
                args.first().map(|v| v.as_num()).unwrap_or(4.0).max(0.1),
            )),
            "adjustLevels" => {
                let in_b = args
                    .first()
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(0);
                let in_w = args
                    .get(1)
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(255);
                let gamma = args.get(2).map(|v| v.as_num() as f32).unwrap_or(1.0);
                let out_b = args
                    .get(3)
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(0);
                let out_w = args
                    .get(4)
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(255);
                let params = LevelsParams {
                    rgb: LevelsChannel {
                        input_black: in_b,
                        input_white: in_w.max(in_b.saturating_add(1)),
                        gamma: gamma.clamp(0.1, 9.99),
                        output_black: out_b,
                        output_white: out_w,
                    },
                    ..Default::default()
                };
                let (r_l, g_l, b_l) = levels_luts_rgb8(params);
                Some(GpuBatchOp::LutRgb8 {
                    r: Box::new(r_l),
                    g: Box::new(g_l),
                    b: Box::new(b_l),
                })
            }
            "adjustBrightnessContrast" => {
                let b = args.first().map(|v| v.as_num().round() as i32).unwrap_or(0);
                let c = args.get(1).map(|v| v.as_num().round() as i32).unwrap_or(0);
                let lut = brightness_contrast_lut_rgb8(b, c);
                Some(GpuBatchOp::LutRgb8 {
                    r: Box::new(lut),
                    g: Box::new(lut),
                    b: Box::new(lut),
                })
            }
            "adjustHueSaturation" => Some(GpuBatchOp::HueSatMaster {
                hue: args.first().map(|v| v.as_num().round() as i32).unwrap_or(0),
                sat: args.get(1).map(|v| v.as_num().round() as i32).unwrap_or(0),
                light: args.get(2).map(|v| v.as_num().round() as i32).unwrap_or(0),
            }),
            _ => None,
        };
        if let Some(op) = batch_op {
            if self.try_enqueue_gpu_op(didx, lid, op, ctx) {
                return Ok(JsVal::Undefined);
            }
        }

        self.flush_gpu_batch(ctx, true);
        let Some(doc) = ctx.documents.get_mut(didx) else {
            return Ok(JsVal::Undefined);
        };
        let gpu = ctx.engine.as_deref();
        // Zero-copy dispatch: out-of-place filters read `&Surface` directly without
        // cloning the 48 MB layer buffer first, while in-place / GPU filters mutate
        // `Arc::make_mut` in place (zero clone whenever strong_count == 1).
        let Some(layer) = doc.layer_mut(lid) else {
            return Ok(JsVal::Undefined);
        };
        let LayerContent::Raster(ref mut arc_surf) = layer.content else {
            return Ok(JsVal::Undefined);
        };

        match method {
            "invert" => {
                // Parallel 64 KB-chunked CPU invert runs in ~0.5 ms vs ~12 ms GPU roundtrip.
                let surf = Arc::make_mut(arc_surf);
                invert_rgba8(surf);
            }
            "desaturate" => {
                let out = desaturate(arc_surf);
                *arc_surf = Arc::new(out);
            }
            "applyGaussianBlur" => {
                let r = args.first().map(|v| v.as_num()).unwrap_or(2.0).max(0.1);
                if let Some(eng) = gpu {
                    eng.gaussian_blur(Arc::make_mut(arc_surf), r);
                } else {
                    let out = gaussian_blur(arc_surf, r);
                    *arc_surf = Arc::new(out);
                }
            }
            "applyUnSharpMask" => {
                let amt = args.first().map(|v| v.as_num()).unwrap_or(100.0);
                let r = args.get(1).map(|v| v.as_num()).unwrap_or(1.5).max(0.1);
                let thr = args
                    .get(2)
                    .map(|v| v.as_num().round().max(0.0) as i32)
                    .unwrap_or(0);
                if let Some(eng) = gpu {
                    eng.unsharp_mask(Arc::make_mut(arc_surf), amt, r, thr.clamp(0, 255) as u8);
                } else {
                    let out = unsharp_mask(arc_surf, amt, r, thr);
                    *arc_surf = Arc::new(out);
                }
            }
            "applyMotionBlur" => {
                let angle = args.first().map(|v| v.as_num()).unwrap_or(0.0);
                let dist = args.get(1).map(|v| v.as_num()).unwrap_or(10.0).max(1.0);
                if let Some(eng) = gpu {
                    eng.motion_blur(Arc::make_mut(arc_surf), angle, dist);
                } else {
                    let out = motion_blur(arc_surf, angle, dist);
                    *arc_surf = Arc::new(out);
                }
            }
            "applyMedianNoise" => {
                let r = args
                    .first()
                    .map(|v| v.as_num().round().max(1.0) as usize)
                    .unwrap_or(2);
                let out = median(arc_surf, r);
                *arc_surf = Arc::new(out);
            }
            "applyDustAndScratches" => {
                let r = args
                    .first()
                    .map(|v| v.as_num().round().max(1.0) as usize)
                    .unwrap_or(2);
                let t = args
                    .get(1)
                    .map(|v| v.as_num().round().max(0.0) as u8)
                    .unwrap_or(0);
                let out = dust_and_scratches(arc_surf, r, t);
                *arc_surf = Arc::new(out);
            }
            "applySharpen" => {
                let out = sharpen_3x3(arc_surf);
                *arc_surf = Arc::new(out);
            }
            "applySharpenMore" => {
                let out = sharpen_more_3x3(arc_surf);
                *arc_surf = Arc::new(out);
            }
            "applyHighPass" => {
                let r = args.first().map(|v| v.as_num()).unwrap_or(4.0).max(0.1);
                if let Some(eng) = gpu {
                    eng.high_pass(Arc::make_mut(arc_surf), r);
                } else {
                    let out = high_pass(arc_surf, r);
                    *arc_surf = Arc::new(out);
                }
            }
            "applyAverage" => {
                let out = average_filter(arc_surf);
                *arc_surf = Arc::new(out);
            }
            "applyEmboss" => {
                let angle = args.first().map(|v| v.as_num()).unwrap_or(135.0);
                let h = args
                    .get(1)
                    .map(|v| v.as_num().round().max(1.0) as i32)
                    .unwrap_or(3);
                let amt = args
                    .get(2)
                    .map(|v| v.as_num().round() as i32)
                    .unwrap_or(100);
                let out = emboss(arc_surf, angle, h, amt);
                *arc_surf = Arc::new(out);
            }
            "adjustLevels" => {
                let in_b = args
                    .first()
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(0);
                let in_w = args
                    .get(1)
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(255);
                let gamma = args.get(2).map(|v| v.as_num() as f32).unwrap_or(1.0);
                let out_b = args
                    .get(3)
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(0);
                let out_w = args
                    .get(4)
                    .map(|v| v.as_num().clamp(0.0, 255.0) as u8)
                    .unwrap_or(255);
                let params = LevelsParams {
                    rgb: LevelsChannel {
                        input_black: in_b,
                        input_white: in_w.max(in_b.saturating_add(1)),
                        gamma: gamma.clamp(0.1, 9.99),
                        output_black: out_b,
                        output_white: out_w,
                    },
                    ..Default::default()
                };
                let out = levels(arc_surf, params);
                *arc_surf = Arc::new(out);
            }
            "adjustBrightnessContrast" => {
                let b = args.first().map(|v| v.as_num().round() as i32).unwrap_or(0);
                let c = args.get(1).map(|v| v.as_num().round() as i32).unwrap_or(0);
                let out = brightness_contrast(arc_surf, b, c, false);
                *arc_surf = Arc::new(out);
            }
            "adjustHueSaturation" => {
                let h = args.first().map(|v| v.as_num().round() as i32).unwrap_or(0);
                let s = args.get(1).map(|v| v.as_num().round() as i32).unwrap_or(0);
                let l = args.get(2).map(|v| v.as_num().round() as i32).unwrap_or(0);
                let mut params = HueSaturationParams::default();
                params.master.hue = h;
                params.master.saturation = s;
                params.master.lightness = l;
                let out = hue_saturation(arc_surf, &params);
                *arc_surf = Arc::new(out);
            }
            "posterize" => {
                let lv = args
                    .first()
                    .map(|v| v.as_num().round().clamp(2.0, 255.0) as u32)
                    .unwrap_or(4);
                let step = 255.0 / (lv.saturating_sub(1).max(1)) as f64;
                let surf = Arc::make_mut(arc_surf);
                for px in surf.bytes_mut().chunks_exact_mut(4) {
                    for ch in &mut px[..3] {
                        let q = ((*ch as f64 / step).round() * step).clamp(0.0, 255.0) as u8;
                        *ch = q;
                    }
                }
            }
            "threshold" => {
                let lv = args
                    .first()
                    .map(|v| v.as_num().round().clamp(1.0, 255.0) as u8)
                    .unwrap_or(128);
                let surf = Arc::make_mut(arc_surf);
                for px in surf.bytes_mut().chunks_exact_mut(4) {
                    let lum =
                        ((px[0] as u32 * 77 + px[1] as u32 * 150 + px[2] as u32 * 29) >> 8) as u8;
                    let v = if lum >= lv { 255 } else { 0 };
                    px[0] = v;
                    px[1] = v;
                    px[2] = v;
                }
            }
            "clear" => {
                let out = Surface::new_with_depth(
                    arc_surf.width(),
                    arc_surf.height(),
                    arc_surf.depth(),
                    arc_surf.color_encoding(),
                );
                *arc_surf = Arc::new(out);
            }
            _ => return Ok(JsVal::Undefined),
        }

        doc.revision += 1;
        Ok(JsVal::Undefined)
    }

    fn call_selection_method(
        &mut self,
        didx: usize,
        method: &str,
        args: Vec<JsVal>,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        self.flush_gpu_batch(ctx, true);
        let Some(doc) = ctx.documents.get_mut(didx) else {
            return Ok(JsVal::Undefined);
        };
        match method {
            "selectAll" => {
                doc.selection = Some(Arc::new(SelectionMask::full(doc.width, doc.height)));
                doc.revision += 1;
            }
            "deselect" => {
                if doc.selection.is_some() {
                    let prev_tok = self.doc_history_token.get(&didx).copied().unwrap_or(0);
                    if prev_tok < self.history_states.len() {
                        self.history_states[prev_tok] = doc.selection.clone();
                    }
                    let new_tok = self.history_states.len();
                    self.history_states.push(None);
                    self.doc_history_token.insert(didx, new_tok);
                }
                doc.selection = None;
                doc.revision += 1;
            }
            "invert" => {
                if let Some(sel) = doc.selection.as_ref() {
                    let mut next = (**sel).clone();
                    for v in &mut next.coverage {
                        *v = 255 - *v;
                    }
                    doc.selection = Some(Arc::new(next));
                    doc.revision += 1;
                }
            }
            "expand" => {
                let r = args.first().map(|v| v.as_num()).unwrap_or(1.0).max(0.0);
                if let Some(sel) = doc.selection.as_ref() {
                    let next = expand_selection(sel, r);
                    doc.selection = Some(Arc::new(next));
                    doc.revision += 1;
                }
            }
            "contract" => {
                let r = args.first().map(|v| v.as_num()).unwrap_or(1.0).max(0.0);
                if let Some(sel) = doc.selection.as_ref() {
                    let next = expand_selection(sel, -r);
                    doc.selection = Some(Arc::new(next));
                    doc.revision += 1;
                }
            }
            "select" => {
                // `selection.select([[x0, y0], [x1, y0], [x1, y1], [x0, y1]])`
                if let Some(JsVal::Array(pts)) = args.first() {
                    let mut min_x = u32::MAX;
                    let mut min_y = u32::MAX;
                    let mut max_x = 0u32;
                    let mut max_y = 0u32;
                    for pt in pts {
                        if let JsVal::Array(pair) = pt {
                            if pair.len() >= 2 {
                                let x = pair[0].as_num().round().max(0.0) as u32;
                                let y = pair[1].as_num().round().max(0.0) as u32;
                                min_x = min_x.min(x);
                                min_y = min_y.min(y);
                                max_x = max_x.max(x);
                                max_y = max_y.max(y);
                            }
                        }
                    }
                    if min_x < max_x && min_y < max_y {
                        doc.selection = Some(Arc::new(SelectionMask::rect(
                            doc.width,
                            doc.height,
                            min_x,
                            min_y,
                            max_x - min_x,
                            max_y - min_y,
                        )));
                        doc.revision += 1;
                    }
                }
            }
            "feather" => {
                let r = args.first().map(|v| v.as_num()).unwrap_or(2.0).max(0.1);
                if let Some(sel) = doc.selection.as_ref() {
                    let mut rgba = Vec::with_capacity((sel.width * sel.height * 4) as usize);
                    for &v in &sel.coverage {
                        rgba.extend_from_slice(&[v, v, v, 255]);
                    }
                    if let Ok(msurf) = Surface::from_rgba8(sel.width, sel.height, rgba) {
                        let fsurf = feather_mask(&msurf, r);
                        let cov: Vec<u8> = fsurf.bytes().chunks_exact(4).map(|p| p[0]).collect();
                        doc.selection = Some(Arc::new(SelectionMask {
                            width: sel.width,
                            height: sel.height,
                            coverage: cov,
                        }));
                        doc.revision += 1;
                    }
                }
            }
            "fill" => {
                let rgb = args
                    .first()
                    .map(|v| extract_rgb(v, ctx.fg_rgb))
                    .unwrap_or(ctx.fg_rgb);
                let opacity_pct = args
                    .get(2)
                    .map(|v| v.as_num().clamp(0.0, 100.0))
                    .unwrap_or(100.0);
                let op_u8 = ((opacity_pct * 255.0 / 100.0).round() as u32).min(255);
                let lid = doc
                    .active_layer_id
                    .or_else(|| doc.layers.last().map(|l| l.id));
                let sel = doc.selection.clone();
                if let Some(lid) = lid {
                    if let Some(mut surf) = doc.layer(lid).and_then(|l| l.raster_surface()).cloned()
                    {
                        let w = surf.width();
                        let h = surf.height();
                        for y in 0..h {
                            for x in 0..w {
                                let cov = sel
                                    .as_ref()
                                    .map(|m| {
                                        if x < m.width && y < m.height {
                                            m.coverage[(y * m.width + x) as usize]
                                        } else {
                                            0
                                        }
                                    })
                                    .unwrap_or(255);
                                if cov > 0 {
                                    let idx = ((y * w + x) * 4) as usize;
                                    let a = (cov as u32 * op_u8 + 127) / 255;
                                    let inv = 255 - a;
                                    let px = &mut surf.bytes_mut()[idx..idx + 4];
                                    px[0] = ((rgb[0] as u32 * a + px[0] as u32 * inv + 127) / 255)
                                        as u8;
                                    px[1] = ((rgb[1] as u32 * a + px[1] as u32 * inv + 127) / 255)
                                        as u8;
                                    px[2] = ((rgb[2] as u32 * a + px[2] as u32 * inv + 127) / 255)
                                        as u8;
                                    px[3] = 255;
                                }
                            }
                        }
                        if let Some(l) = doc.layer_mut(lid) {
                            l.content = LayerContent::Raster(Arc::new(surf));
                            doc.revision += 1;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(JsVal::Undefined)
    }

    fn call_action_descriptor_method(
        &mut self,
        idx: usize,
        method: &str,
        args: Vec<JsVal>,
        ctx: &ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        let key_id = args.first().map(|v| v.as_num() as i64).unwrap_or(0);
        let key = ctx.resolve_type_id(key_id);
        let Some(desc) = self.descriptors.get_mut(idx) else {
            return Ok(JsVal::Undefined);
        };
        match method {
            "putDouble" => {
                let v = args.get(1).map(|x| x.as_num()).unwrap_or(0.0);
                desc.fields.insert(key, PsValue::Double(v));
            }
            "putUnitDouble" => {
                let unit_id = args.get(1).map(|x| x.as_num() as i64).unwrap_or(0);
                let unit = ctx.resolve_type_id(unit_id);
                let v = args.get(2).map(|x| x.as_num()).unwrap_or(0.0);
                desc.fields
                    .insert(key, PsValue::UnitFloat { unit, value: v });
            }
            "putInteger" => {
                let v = args.get(1).map(|x| x.as_num().round() as i32).unwrap_or(0);
                desc.fields.insert(key, PsValue::Integer(v));
            }
            "putBoolean" => {
                let v = args.get(1).map(|x| x.is_truthy()).unwrap_or(false);
                desc.fields.insert(key, PsValue::Bool(v));
            }
            "putString" => {
                let v = args
                    .get(1)
                    .map(|x| x.to_display_string())
                    .unwrap_or_default();
                desc.fields.insert(key, PsValue::String(v));
            }
            "putEnumerated" => {
                let t_id = args.get(1).map(|x| x.as_num() as i64).unwrap_or(0);
                let v_id = args.get(2).map(|x| x.as_num() as i64).unwrap_or(0);
                desc.fields.insert(
                    key,
                    PsValue::Enum {
                        type_id: ctx.resolve_type_id(t_id),
                        value: ctx.resolve_type_id(v_id),
                    },
                );
            }
            "putObject" => {
                let class_id =
                    ctx.resolve_type_id(args.get(1).map(|x| x.as_num() as i64).unwrap_or(0));
                let sub = match args.get(2) {
                    Some(JsVal::HostRef(HostKind::ActionDescriptor(si))) => {
                        self.descriptors.get(*si).cloned()
                    }
                    _ => None,
                };
                if let Some(mut sdesc) = sub {
                    sdesc.class_id = class_id;
                    if let Some(d) = self.descriptors.get_mut(idx) {
                        d.fields.insert(key, PsValue::Descriptor(sdesc));
                    }
                }
            }
            "putList" => {
                let items = match args.get(1) {
                    Some(JsVal::HostRef(HostKind::ActionList(li))) => {
                        self.lists.get(*li).cloned().unwrap_or_default()
                    }
                    _ => Vec::new(),
                };
                if let Some(d) = self.descriptors.get_mut(idx) {
                    d.fields.insert(key, PsValue::List(items));
                }
            }
            "putReference" => {
                let r = match args.get(1) {
                    Some(JsVal::HostRef(HostKind::ActionReference(ri))) => {
                        self.references.get(*ri).cloned().unwrap_or_default()
                    }
                    _ => Vec::new(),
                };
                if let Some(d) = self.descriptors.get_mut(idx) {
                    d.fields.insert(key, PsValue::Reference(r));
                }
            }
            _ => {}
        }
        Ok(JsVal::Undefined)
    }

    fn call_action_reference_method(
        &mut self,
        idx: usize,
        method: &str,
        args: Vec<JsVal>,
        ctx: &ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        let Some(r) = self.references.get_mut(idx) else {
            return Ok(JsVal::Undefined);
        };
        let cls = ctx.resolve_type_id(args.first().map(|v| v.as_num() as i64).unwrap_or(0));
        let item = match method {
            "putName" => PsReference::Name {
                name: String::new(),
                class_id: cls,
                value: args
                    .get(1)
                    .map(|v| v.to_display_string())
                    .unwrap_or_default(),
            },
            "putProperty" => PsReference::Property {
                name: String::new(),
                class_id: cls,
                key_id: ctx.resolve_type_id(args.get(1).map(|v| v.as_num() as i64).unwrap_or(0)),
            },
            "putIdentifier" => PsReference::Identifier {
                name: String::new(),
                class_id: cls,
                id: args.get(1).map(|v| v.as_num() as i32).unwrap_or(0),
            },
            "putIndex" => PsReference::Index {
                name: String::new(),
                class_id: cls,
                index: args.get(1).map(|v| v.as_num() as i32).unwrap_or(0),
            },
            "putOffset" => PsReference::Offset {
                name: String::new(),
                class_id: cls,
                offset: args.get(1).map(|v| v.as_num() as i32).unwrap_or(0),
            },
            "putEnumerated" => PsReference::Enumerated {
                name: String::new(),
                class_id: cls,
                type_id: ctx.resolve_type_id(args.get(1).map(|v| v.as_num() as i64).unwrap_or(0)),
                value: ctx.resolve_type_id(args.get(2).map(|v| v.as_num() as i64).unwrap_or(0)),
            },
            _ => PsReference::Class {
                name: String::new(),
                class_id: cls,
            },
        };
        r.push(item);
        Ok(JsVal::Undefined)
    }

    fn call_action_list_method(
        &mut self,
        idx: usize,
        method: &str,
        args: Vec<JsVal>,
        ctx: &ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        let val = match method {
            "putDouble" => PsValue::Double(args.first().map(|x| x.as_num()).unwrap_or(0.0)),
            "putInteger" => PsValue::Integer(args.first().map(|x| x.as_num() as i32).unwrap_or(0)),
            "putBoolean" => PsValue::Bool(args.first().map(|x| x.is_truthy()).unwrap_or(false)),
            "putString" => PsValue::String(
                args.first()
                    .map(|x| x.to_display_string())
                    .unwrap_or_default(),
            ),
            "putObject" => {
                let class_id =
                    ctx.resolve_type_id(args.first().map(|x| x.as_num() as i64).unwrap_or(0));
                let mut d = match args.get(1) {
                    Some(JsVal::HostRef(HostKind::ActionDescriptor(si))) => {
                        self.descriptors.get(*si).cloned().unwrap_or(PsDescriptor {
                            name: String::new(),
                            class_id: class_id.clone(),
                            fields: BTreeMap::new(),
                        })
                    }
                    _ => PsDescriptor {
                        name: String::new(),
                        class_id: class_id.clone(),
                        fields: BTreeMap::new(),
                    },
                };
                d.class_id = class_id;
                PsValue::Descriptor(d)
            }
            _ => PsValue::Bool(false),
        };
        if let Some(list) = self.lists.get_mut(idx) {
            list.push(val);
        }
        Ok(JsVal::Undefined)
    }

    /// Executes Adobe UXP `require("photoshop").action.batchPlay(descriptors, options)` directly
    /// through Russet's Photoshop-calibrated ATN engine!
    fn exec_uxp_batch_play(
        &mut self,
        args: Vec<JsVal>,
        ctx: &mut ScriptContext<'_>,
    ) -> Result<JsVal, String> {
        let Some(JsVal::Array(descs)) = args.into_iter().next() else {
            return Ok(JsVal::Array(vec![]));
        };
        let mut results = Vec::new();
        for item in descs {
            if let JsVal::Object(map) = item {
                let obj_name = map
                    .get("_obj")
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                let event_id = uxp_obj_to_atn_event(&obj_name);
                let mut fields = BTreeMap::new();
                for (k, v) in &map {
                    if k == "_obj" || k == "_target" {
                        continue;
                    }
                    let ps_key = uxp_field_to_atn_key(k);
                    fields.insert(ps_key, js_val_to_ps_value(v));
                }
                let step = AtnStep {
                    expanded: false,
                    enabled: true,
                    with_dialog: false,
                    dialog_options: 0,
                    event_id: event_id.clone(),
                    display_name: obj_name.clone(),
                    descriptor: Some(PsDescriptor {
                        name: String::new(),
                        class_id: event_id,
                        fields,
                    }),
                };
                let action = AtnAction {
                    function_key: 0,
                    shift_key: false,
                    command_key: false,
                    color_index: 0,
                    expanded: false,
                    name: format!("UXP batchPlay: {obj_name}"),
                    steps: vec![step],
                };
                if let Some(doc) = ctx.active_doc_mut() {
                    let rep = play_atn_action(doc, &action);
                    ctx.actions_executed += 1;
                    let mut r = BTreeMap::new();
                    r.insert("_obj".into(), JsVal::Str(obj_name));
                    r.insert("executed".into(), JsVal::Num(rep.executed_steps as f64));
                    results.push(JsVal::Object(r));
                }
            }
        }
        Ok(JsVal::Array(results))
    }

    fn extract_path_arg(&self, arg: Option<&JsVal>) -> String {
        let Some(v) = arg else {
            return String::new();
        };
        match v {
            JsVal::HostRef(HostKind::FileObj(fid)) => self
                .files
                .get(*fid)
                .map(|f| f.path.to_string_lossy().to_string())
                .unwrap_or_default(),
            JsVal::HostRef(HostKind::FolderObj(p)) => p.clone(),
            JsVal::Object(m) => {
                if let Some(p) = m.get("fsName").or_else(|| m.get("fullName")) {
                    expand_tilde_path(&p.to_display_string())
                } else {
                    String::new()
                }
            }
            _ => expand_tilde_path(&v.to_display_string()),
        }
    }

    fn add_script_ui_control(
        &mut self,
        wid: usize,
        parent_cid: Option<usize>,
        args: &[JsVal],
    ) -> JsVal {
        let Some(win) = self.script_ui_windows.get_mut(wid) else {
            return JsVal::Undefined;
        };
        let kind = args
            .first()
            .map(|v| v.to_display_string().to_lowercase())
            .unwrap_or_else(|| "statictext".into());
        let cid = win.controls.len();
        let id = format!("w{wid}_c{cid}");
        let mut text = String::new();
        let mut value = 0.0_f64;
        let mut bool_value = false;
        let mut min_value = 0.0_f64;
        let mut max_value = 100.0_f64;
        let mut items = Vec::new();
        let selected_index = 0_usize;

        match kind.as_str() {
            "slider" => {
                value = args.get(2).map(|v| v.as_num()).unwrap_or(50.0);
                min_value = args.get(3).map(|v| v.as_num()).unwrap_or(0.0);
                max_value = args.get(4).map(|v| v.as_num()).unwrap_or(100.0);
            }
            "dropdownlist" | "listbox" => {
                if let Some(JsVal::Array(arr)) = args.get(2) {
                    items = arr.iter().map(|v| v.to_display_string()).collect();
                } else if let Some(v) = args.get(2) {
                    if !matches!(v, JsVal::Undefined | JsVal::Null) {
                        items.push(v.to_display_string());
                    }
                }
            }
            "checkbox" | "radiobutton" => {
                text = args
                    .get(2)
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
                bool_value = args.get(3).map(|v| v.is_truthy()).unwrap_or(false);
            }
            _ => {
                text = args
                    .get(2)
                    .map(|v| v.to_display_string())
                    .unwrap_or_default();
            }
        }

        win.controls.push(ScriptUiCtrlState {
            id,
            kind,
            text,
            value,
            bool_value,
            min_value,
            max_value,
            items,
            selected_index,
            children: Vec::new(),
        });
        if let Some(pcid) = parent_cid {
            if let Some(parent) = win.controls.get_mut(pcid) {
                parent.children.push(cid);
            }
        } else {
            win.root_children.push(cid);
        }
        JsVal::HostRef(HostKind::ScriptUiControl(wid, cid))
    }
}

fn uxp_obj_to_atn_event(name: &str) -> String {
    match name {
        "gaussianBlur" => "GsnB".into(),
        "unsharpMask" => "UnsM".into(),
        "invert" => "Invr".into(),
        "desaturate" => "Dstt".into(),
        "brightnessEvent" | "brightnessContrast" => "BrgC".into(),
        "levels" => "Lvls".into(),
        "hueSaturation" => "HStr".into(),
        "highPass" => "HghP".into(),
        "motionBlur" => "MtnB".into(),
        "posterization" | "posterize" => "Pstr".into(),
        "thresholdClassEvent" | "threshold" => "Thrs".into(),
        "flattenImage" => "FltI".into(),
        "duplicate" => "Dplc".into(),
        "vibrance" => "vibrance".into(),
        other => other.to_string(),
    }
}

fn uxp_field_to_atn_key(k: &str) -> String {
    match k {
        "radius" => "Rds ".into(),
        "amount" => "Amnt".into(),
        "threshold" => "Thsh".into(),
        "brightness" => "Brgh".into(),
        "contrast" => "Cntr".into(),
        "angle" => "Angl".into(),
        "distance" => "Dstn".into(),
        "levels" => "Lvls".into(),
        "vibrance" => "vibrance".into(),
        "saturation" => "Strt".into(),
        other => other.to_string(),
    }
}

fn js_val_to_ps_value(v: &JsVal) -> PsValue {
    match v {
        JsVal::Bool(b) => PsValue::Bool(*b),
        JsVal::Num(n) => PsValue::Double(*n),
        JsVal::Str(s) => PsValue::String(s.clone()),
        JsVal::Array(a) => PsValue::List(a.iter().map(js_val_to_ps_value).collect()),
        JsVal::Object(m) => {
            if let (Some(u), Some(val)) = (m.get("_unit"), m.get("_value")) {
                let unit = match u.to_display_string().as_str() {
                    "pixelsUnit" => "#Pxl".into(),
                    "percentUnit" => "#Prc".into(),
                    "angleUnit" => "#Ang".into(),
                    other => other.to_string(),
                };
                return PsValue::UnitFloat {
                    unit,
                    value: val.as_num(),
                };
            }
            if let (Some(t), Some(val)) = (m.get("_enum"), m.get("_value")) {
                return PsValue::Enum {
                    type_id: t.to_display_string(),
                    value: val.to_display_string(),
                };
            }
            let mut fields = BTreeMap::new();
            for (k, fv) in m {
                if k != "_obj" {
                    fields.insert(uxp_field_to_atn_key(k), js_val_to_ps_value(fv));
                }
            }
            PsValue::Descriptor(PsDescriptor {
                name: String::new(),
                class_id: m
                    .get("_obj")
                    .map(|x| x.to_display_string())
                    .unwrap_or_default(),
                fields,
            })
        }
        _ => PsValue::Bool(false),
    }
}

fn js_eq(a: &JsVal, b: &JsVal) -> bool {
    match (a, b) {
        (JsVal::Null, JsVal::Null)
        | (JsVal::Undefined, JsVal::Undefined)
        | (JsVal::Null, JsVal::Undefined)
        | (JsVal::Undefined, JsVal::Null) => true,
        (JsVal::Bool(x), JsVal::Bool(y)) => x == y,
        (JsVal::Num(x), JsVal::Num(y)) => (x - y).abs() < 1e-9,
        (JsVal::Str(x), JsVal::Str(y)) => x == y,
        _ => false,
    }
}

#[allow(dead_code)]
fn solid_color_js(rgb: [u8; 3]) -> JsVal {
    let mut inner = BTreeMap::new();
    inner.insert("red".into(), JsVal::Num(rgb[0] as f64));
    inner.insert("green".into(), JsVal::Num(rgb[1] as f64));
    inner.insert("blue".into(), JsVal::Num(rgb[2] as f64));
    inner.insert(
        "hexValue".into(),
        JsVal::Str(format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])),
    );
    let mut outer = BTreeMap::new();
    outer.insert("rgb".into(), JsVal::Object(inner));
    JsVal::Object(outer)
}

fn extract_rgb(v: &JsVal, fallback: [u8; 3]) -> [u8; 3] {
    if let JsVal::Object(m) = v {
        if let Some(JsVal::Object(rgb)) = m.get("rgb") {
            let r = rgb
                .get("red")
                .map(|x| x.as_num().clamp(0.0, 255.0) as u8)
                .unwrap_or(fallback[0]);
            let g = rgb
                .get("green")
                .map(|x| x.as_num().clamp(0.0, 255.0) as u8)
                .unwrap_or(fallback[1]);
            let b = rgb
                .get("blue")
                .map(|x| x.as_num().clamp(0.0, 255.0) as u8)
                .unwrap_or(fallback[2]);
            return [r, g, b];
        }
    }
    fallback
}

fn parse_extendscript_blend_mode(s: &str) -> BlendMode {
    match s.to_uppercase().as_str() {
        "MULTIPLY" => BlendMode::Multiply,
        "SCREEN" => BlendMode::Screen,
        "OVERLAY" => BlendMode::Overlay,
        "DARKEN" => BlendMode::Darken,
        "LIGHTEN" => BlendMode::Lighten,
        "COLORDODGE" => BlendMode::ColorDodge,
        "COLORBURN" => BlendMode::ColorBurn,
        "LINEARBURN" => BlendMode::LinearBurn,
        "LINEARDODGE" => BlendMode::LinearDodge,
        "SOFTLIGHT" => BlendMode::SoftLight,
        "HARDLIGHT" => BlendMode::HardLight,
        "VIVIDLIGHT" => BlendMode::VividLight,
        "LINEARLIGHT" => BlendMode::LinearLight,
        "PINLIGHT" => BlendMode::PinLight,
        "HARDMIX" => BlendMode::HardMix,
        "DIFFERENCE" => BlendMode::Difference,
        "EXCLUSION" => BlendMode::Exclusion,
        "SUBTRACT" => BlendMode::Subtract,
        "DIVIDE" => BlendMode::Divide,
        "HUE" => BlendMode::Hue,
        "SATURATION" => BlendMode::Saturation,
        "COLOR" => BlendMode::Color,
        "LUMINOSITY" => BlendMode::Luminosity,
        "DISSOLVE" => BlendMode::Dissolve,
        other => map_ps_blend_mode(other).unwrap_or(BlendMode::Normal),
    }
}
