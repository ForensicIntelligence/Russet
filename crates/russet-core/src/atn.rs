//! Native Adobe Photoshop binary Action (`.atn`, v16) parser and Action Descriptor AST.
//!
//! Decodes Photoshop `.atn` files into strongly-typed `AtnActionSet`, `AtnAction`, `AtnStep`,
//! `PsDescriptor`, `PsValue`, and `PsReference` structures with zero external dependencies.

use std::collections::BTreeMap;

/// Error returned while decoding a binary `.atn` file or Action Descriptor stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtnParseError {
    pub offset: usize,
    pub message: String,
}

impl std::fmt::Display for AtnParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ATN parse error at byte {}: {}",
            self.offset, self.message
        )
    }
}

impl std::error::Error for AtnParseError {}

/// A Photoshop Action Reference (`obj `) element inside an Action Descriptor.
#[derive(Debug, Clone, PartialEq)]
pub enum PsReference {
    Property {
        name: String,
        class_id: String,
        key_id: String,
    },
    Class {
        name: String,
        class_id: String,
    },
    Enumerated {
        name: String,
        class_id: String,
        type_id: String,
        value: String,
    },
    Offset {
        name: String,
        class_id: String,
        offset: i32,
    },
    Identifier {
        name: String,
        class_id: String,
        id: i32,
    },
    Index {
        name: String,
        class_id: String,
        index: i32,
    },
    Name {
        name: String,
        class_id: String,
        value: String,
    },
}

/// Typed value inside a Photoshop Action Descriptor (`Objc`).
#[derive(Debug, Clone, PartialEq)]
pub enum PsValue {
    Descriptor(PsDescriptor),
    List(Vec<PsValue>),
    Double(f64),
    UnitFloat {
        unit: String,
        value: f64,
    },
    String(String),
    Enum {
        type_id: String,
        value: String,
    },
    Integer(i32),
    LargeInteger(i64),
    Bool(bool),
    Class {
        name: String,
        class_id: String,
    },
    Reference(Vec<PsReference>),
    Alias(Vec<u8>),
    RawData(Vec<u8>),
    PathData(Vec<u8>),
    ObjectArray {
        class_id: String,
        item_count: u32,
        fields: BTreeMap<String, (String, Vec<f64>)>,
    },
}

impl PsValue {
    pub fn as_desc(&self) -> Option<&PsDescriptor> {
        match self {
            Self::Descriptor(d) => Some(d),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[PsValue]> {
        match self {
            Self::List(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Double(v) | Self::UnitFloat { value: v, .. } => Some(*v),
            Self::Integer(v) => Some(*v as f64),
            Self::LargeInteger(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Integer(v) => Some(*v),
            Self::LargeInteger(v) => Some(*v as i32),
            Self::Double(v) | Self::UnitFloat { value: v, .. } => Some(v.round() as i32),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_enum(&self) -> Option<(&str, &str)> {
        match self {
            Self::Enum { type_id, value } => Some((type_id.as_str(), value.as_str())),
            _ => None,
        }
    }

    pub fn as_refs(&self) -> Option<&[PsReference]> {
        match self {
            Self::Reference(r) => Some(r.as_slice()),
            _ => None,
        }
    }
}

/// Photoshop Action Descriptor (`Objc` / `GlbO`).
#[derive(Debug, Clone, PartialEq)]
pub struct PsDescriptor {
    pub name: String,
    pub class_id: String,
    pub fields: BTreeMap<String, PsValue>,
}

impl PsDescriptor {
    pub fn get(&self, key: &str) -> Option<&PsValue> {
        self.fields.get(key)
    }

    pub fn get_desc(&self, key: &str) -> Option<&PsDescriptor> {
        self.get(key).and_then(PsValue::as_desc)
    }

    pub fn get_list(&self, key: &str) -> Option<&[PsValue]> {
        self.get(key).and_then(PsValue::as_list)
    }

    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(PsValue::as_f64)
    }

    pub fn get_i32(&self, key: &str) -> Option<i32> {
        self.get(key).and_then(PsValue::as_i32)
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(PsValue::as_bool)
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(PsValue::as_str)
    }

    pub fn get_enum(&self, key: &str) -> Option<(&str, &str)> {
        self.get(key).and_then(PsValue::as_enum)
    }

    pub fn get_refs(&self, key: &str) -> Option<&[PsReference]> {
        self.get(key).and_then(PsValue::as_refs)
    }

    /// Extracts an 8-bit RGB triple from an `RGBC` descriptor (`Rd  `, `Grn `, `Bl  ` in `0..=255`).
    pub fn as_rgb8(&self) -> Option<[u8; 3]> {
        let r = self.get_f64("Rd  ")?.round().clamp(0.0, 255.0) as u8;
        let g = self.get_f64("Grn ")?.round().clamp(0.0, 255.0) as u8;
        let b = self.get_f64("Bl  ")?.round().clamp(0.0, 255.0) as u8;
        Some([r, g, b])
    }

    /// Parses a standalone Photoshop binary Descriptor (immediately after the 4-byte version `16`).
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self, AtnParseError> {
        let mut r = Cursor::new(bytes);
        r.read_descriptor()
    }
}

/// A single recorded command step inside a Photoshop Action.
#[derive(Debug, Clone, PartialEq)]
pub struct AtnStep {
    pub expanded: bool,
    pub enabled: bool,
    pub with_dialog: bool,
    pub dialog_options: u8,
    /// Event identifier (either 4-char OSType like `"Mk  "` / `"setd"` or stringID like `"make"` / `"denoise"`).
    pub event_id: String,
    /// Human-readable command name stored in the `.atn` file (e.g. `"Make"`, `"Set"`, `"Reduce Noise"`).
    pub display_name: String,
    /// Optional Action Descriptor payload.
    pub descriptor: Option<PsDescriptor>,
}

/// A single Photoshop Action containing an ordered list of steps.
#[derive(Debug, Clone, PartialEq)]
pub struct AtnAction {
    pub function_key: u16,
    pub shift_key: bool,
    pub command_key: bool,
    pub color_index: u16,
    pub name: String,
    pub expanded: bool,
    pub steps: Vec<AtnStep>,
}

/// A decoded Photoshop `.atn` Action Set containing one or more `AtnAction` entries.
#[derive(Debug, Clone, PartialEq)]
pub struct AtnActionSet {
    pub version: u32,
    pub name: String,
    pub expanded: bool,
    pub actions: Vec<AtnAction>,
}

impl AtnActionSet {
    /// Parses a binary Adobe Photoshop `.atn` (v16) byte buffer.
    pub fn parse(bytes: &[u8]) -> Result<Self, AtnParseError> {
        let mut r = Cursor::new(bytes);
        let version = r.read_u32()?;
        if version != 16 {
            return Err(r.err(format!(
                "unsupported ATN version {version} (expected Photoshop v16)"
            )));
        }
        let name = r.read_unicode_string()?;
        let expanded = r.read_bool()?;
        let action_count = r.read_u32()? as usize;
        let mut actions = Vec::with_capacity(action_count.min(4096));
        for _ in 0..action_count {
            let function_key = r.read_u16()?;
            let shift_key = r.read_bool()?;
            let command_key = r.read_bool()?;
            let color_index = r.read_u16()?;
            let action_name = r.read_unicode_string()?;
            let action_expanded = r.read_bool()?;
            let step_count = r.read_u32()? as usize;
            let mut steps = Vec::with_capacity(step_count.min(4096));
            for _ in 0..step_count {
                let step_expanded = r.read_bool()?;
                let enabled = r.read_bool()?;
                let with_dialog = r.read_bool()?;
                let dialog_options = r.read_u8()?;
                let form_type = r.read_fourcc()?;
                let event_id = match form_type.as_str() {
                    "TEXT" => r.read_pascal_or_len_string()?,
                    "long" => r.read_fourcc()?,
                    other => {
                        return Err(r.err(format!("unexpected ATN step form '{other}'")));
                    }
                };
                let display_name = r.read_pascal_or_len_string()?;
                let has_descriptor = r.read_i32()?;
                let descriptor = if has_descriptor == -1 {
                    Some(r.read_descriptor()?)
                } else if has_descriptor == 0 {
                    None
                } else {
                    return Err(r.err(format!("unexpected ATN descriptor flag {has_descriptor}")));
                };
                steps.push(AtnStep {
                    expanded: step_expanded,
                    enabled,
                    with_dialog,
                    dialog_options,
                    event_id,
                    display_name,
                    descriptor,
                });
            }
            actions.push(AtnAction {
                function_key,
                shift_key,
                command_key,
                color_index,
                name: action_name,
                expanded: action_expanded,
                steps,
            });
        }
        Ok(Self {
            version,
            name,
            expanded,
            actions,
        })
    }

    /// Finds an action by exact or trimmed name (case-sensitive, falling back to trimmed match).
    pub fn find_action(&self, name: &str) -> Option<&AtnAction> {
        self.actions
            .iter()
            .find(|a| a.name == name)
            .or_else(|| self.actions.iter().find(|a| a.name.trim() == name.trim()))
    }

    /// Encodes this `AtnActionSet` into a binary Adobe Photoshop v16 `.atn` file that loads
    /// and plays back natively inside Adobe Photoshop, Photato, and Russet.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&16u32.to_be_bytes());
        write_unicode_string(&mut out, &self.name);
        out.push(u8::from(self.expanded));
        out.extend_from_slice(&(self.actions.len() as u32).to_be_bytes());
        for action in &self.actions {
            out.extend_from_slice(&action.function_key.to_be_bytes());
            out.push(u8::from(action.shift_key));
            out.push(u8::from(action.command_key));
            out.extend_from_slice(&action.color_index.to_be_bytes());
            write_unicode_string(&mut out, &action.name);
            out.push(u8::from(action.expanded));
            out.extend_from_slice(&(action.steps.len() as u32).to_be_bytes());
            for step in &action.steps {
                out.push(u8::from(step.expanded));
                out.push(u8::from(step.enabled));
                out.push(u8::from(step.with_dialog));
                out.push(step.dialog_options);
                if step.event_id.len() == 4 && step.event_id.is_ascii() {
                    out.extend_from_slice(b"long");
                    out.extend_from_slice(step.event_id.as_bytes());
                } else {
                    out.extend_from_slice(b"TEXT");
                    write_len_string(&mut out, &step.event_id);
                }
                write_len_string(&mut out, &step.display_name);
                if let Some(ref desc) = step.descriptor {
                    out.extend_from_slice(&(-1i32).to_be_bytes());
                    write_descriptor(&mut out, desc);
                } else {
                    out.extend_from_slice(&0i32.to_be_bytes());
                }
            }
        }
        out
    }
}

fn write_unicode_string(out: &mut Vec<u8>, s: &str) {
    let mut units: Vec<u16> = s.encode_utf16().collect();
    units.push(0);
    out.extend_from_slice(&(units.len() as u32).to_be_bytes());
    for u in units {
        out.extend_from_slice(&u.to_be_bytes());
    }
}

fn write_len_string(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    out.extend_from_slice(&(b.len() as u32).to_be_bytes());
    out.extend_from_slice(b);
}

fn write_id(out: &mut Vec<u8>, id: &str) {
    let b = id.as_bytes();
    if b.len() == 4 {
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(b);
    } else {
        out.extend_from_slice(&(b.len() as u32).to_be_bytes());
        out.extend_from_slice(b);
    }
}

fn write_fourcc(out: &mut Vec<u8>, s: &str) {
    let mut buf = [b' '; 4];
    for (dst, &src) in buf.iter_mut().zip(s.as_bytes().iter()) {
        *dst = src;
    }
    out.extend_from_slice(&buf);
}

fn write_descriptor(out: &mut Vec<u8>, d: &PsDescriptor) {
    write_unicode_string(out, &d.name);
    write_id(out, &d.class_id);
    out.extend_from_slice(&(d.fields.len() as u32).to_be_bytes());
    for (k, v) in &d.fields {
        write_id(out, k);
        write_value(out, v);
    }
}

fn write_value(out: &mut Vec<u8>, v: &PsValue) {
    match v {
        PsValue::Descriptor(d) => {
            out.extend_from_slice(b"Objc");
            write_descriptor(out, d);
        }
        PsValue::List(items) => {
            out.extend_from_slice(b"VlLs");
            out.extend_from_slice(&(items.len() as u32).to_be_bytes());
            for it in items {
                write_value(out, it);
            }
        }
        PsValue::Double(f) => {
            out.extend_from_slice(b"doub");
            out.extend_from_slice(&f.to_be_bytes());
        }
        PsValue::UnitFloat { unit, value } => {
            out.extend_from_slice(b"UntF");
            write_fourcc(out, unit);
            out.extend_from_slice(&value.to_be_bytes());
        }
        PsValue::String(s) => {
            out.extend_from_slice(b"TEXT");
            write_unicode_string(out, s);
        }
        PsValue::Enum { type_id, value } => {
            out.extend_from_slice(b"enum");
            write_id(out, type_id);
            write_id(out, value);
        }
        PsValue::Integer(i) => {
            out.extend_from_slice(b"long");
            out.extend_from_slice(&i.to_be_bytes());
        }
        PsValue::LargeInteger(i) => {
            out.extend_from_slice(b"comp");
            out.extend_from_slice(&i.to_be_bytes());
        }
        PsValue::Bool(b) => {
            out.extend_from_slice(b"bool");
            out.push(u8::from(*b));
        }
        PsValue::Class { name, class_id } => {
            out.extend_from_slice(b"type");
            write_unicode_string(out, name);
            write_id(out, class_id);
        }
        PsValue::Reference(refs) => {
            out.extend_from_slice(b"obj ");
            out.extend_from_slice(&(refs.len() as u32).to_be_bytes());
            for r in refs {
                match r {
                    PsReference::Property {
                        name,
                        class_id,
                        key_id,
                    } => {
                        out.extend_from_slice(b"prop");
                        write_unicode_string(out, name);
                        write_id(out, class_id);
                        write_id(out, key_id);
                    }
                    PsReference::Class { name, class_id } => {
                        out.extend_from_slice(b"Clss");
                        write_unicode_string(out, name);
                        write_id(out, class_id);
                    }
                    PsReference::Enumerated {
                        name,
                        class_id,
                        type_id,
                        value,
                    } => {
                        out.extend_from_slice(b"Enmr");
                        write_unicode_string(out, name);
                        write_id(out, class_id);
                        write_id(out, type_id);
                        write_id(out, value);
                    }
                    PsReference::Offset {
                        name,
                        class_id,
                        offset,
                    } => {
                        out.extend_from_slice(b"rele");
                        write_unicode_string(out, name);
                        write_id(out, class_id);
                        out.extend_from_slice(&offset.to_be_bytes());
                    }
                    PsReference::Identifier { name, class_id, id } => {
                        out.extend_from_slice(b"Idnt");
                        write_unicode_string(out, name);
                        write_id(out, class_id);
                        out.extend_from_slice(&id.to_be_bytes());
                    }
                    PsReference::Index {
                        name,
                        class_id,
                        index,
                    } => {
                        out.extend_from_slice(b"indx");
                        write_unicode_string(out, name);
                        write_id(out, class_id);
                        out.extend_from_slice(&index.to_be_bytes());
                    }
                    PsReference::Name {
                        name,
                        class_id,
                        value,
                    } => {
                        out.extend_from_slice(b"name");
                        write_unicode_string(out, name);
                        write_id(out, class_id);
                        write_unicode_string(out, value);
                    }
                }
            }
        }
        PsValue::Alias(b) => {
            out.extend_from_slice(b"alis");
            out.extend_from_slice(&(b.len() as u32).to_be_bytes());
            out.extend_from_slice(b);
        }
        PsValue::RawData(b) => {
            out.extend_from_slice(b"tdta");
            out.extend_from_slice(&(b.len() as u32).to_be_bytes());
            out.extend_from_slice(b);
        }
        PsValue::PathData(b) => {
            out.extend_from_slice(b"Pth ");
            out.extend_from_slice(&(b.len() as u32).to_be_bytes());
            out.extend_from_slice(b);
        }
        PsValue::ObjectArray {
            class_id,
            item_count,
            ..
        } => {
            out.extend_from_slice(b"ObAr");
            out.extend_from_slice(&item_count.to_be_bytes());
            write_unicode_string(out, "");
            write_id(out, class_id);
            out.extend_from_slice(&0u32.to_be_bytes());
        }
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn err(&self, message: impl Into<String>) -> AtnParseError {
        AtnParseError {
            offset: self.pos,
            message: message.into(),
        }
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], AtnParseError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| self.err("offset overflow"))?;
        if end > self.data.len() {
            return Err(self.err(format!(
                "unexpected EOF reading {n} bytes (remaining {})",
                self.data.len().saturating_sub(self.pos)
            )));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, AtnParseError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_bool(&mut self) -> Result<bool, AtnParseError> {
        Ok(self.read_u8()? != 0)
    }

    fn read_u16(&mut self) -> Result<u16, AtnParseError> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, AtnParseError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32, AtnParseError> {
        let b = self.read_bytes(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i64(&mut self) -> Result<i64, AtnParseError> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_f64(&mut self) -> Result<f64, AtnParseError> {
        let b = self.read_bytes(8)?;
        Ok(f64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_fourcc(&mut self) -> Result<String, AtnParseError> {
        let b = self.read_bytes(4)?;
        Ok(b.iter().map(|&c| c as char).collect())
    }

    fn read_pascal_or_len_string(&mut self) -> Result<String, AtnParseError> {
        let n = self.read_u32()? as usize;
        let b = self.read_bytes(n)?;
        Ok(b.iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as char)
            .collect())
    }

    fn read_id(&mut self) -> Result<String, AtnParseError> {
        let n = self.read_u32()? as usize;
        let len = if n == 0 { 4 } else { n };
        let b = self.read_bytes(len)?;
        Ok(b.iter().map(|&c| c as char).collect())
    }

    fn read_unicode_string(&mut self) -> Result<String, AtnParseError> {
        let count = self.read_u32()? as usize;
        let byte_len = count
            .checked_mul(2)
            .ok_or_else(|| self.err("unicode string length overflow"))?;
        let raw = self.read_bytes(byte_len)?;
        let mut units = Vec::with_capacity(count);
        for chunk in raw.chunks_exact(2) {
            units.push(u16::from_be_bytes([chunk[0], chunk[1]]));
        }
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    }

    fn read_descriptor(&mut self) -> Result<PsDescriptor, AtnParseError> {
        let name = self.read_unicode_string()?;
        let class_id = self.read_id()?;
        let count = self.read_u32()? as usize;
        let mut fields = BTreeMap::new();
        for _ in 0..count {
            let key = self.read_id()?;
            let ostype = self.read_fourcc()?;
            let val = self.read_value(&ostype)?;
            fields.insert(key, val);
        }
        Ok(PsDescriptor {
            name,
            class_id,
            fields,
        })
    }

    fn read_value(&mut self, ostype: &str) -> Result<PsValue, AtnParseError> {
        match ostype {
            "Objc" | "GlbO" => Ok(PsValue::Descriptor(self.read_descriptor()?)),
            "VlLs" => {
                let count = self.read_u32()? as usize;
                let mut items = Vec::with_capacity(count.min(4096));
                for _ in 0..count {
                    let item_type = self.read_fourcc()?;
                    items.push(self.read_value(&item_type)?);
                }
                Ok(PsValue::List(items))
            }
            "doub" => Ok(PsValue::Double(self.read_f64()?)),
            "UntF" => {
                let unit = self.read_fourcc()?;
                let value = self.read_f64()?;
                Ok(PsValue::UnitFloat { unit, value })
            }
            "TEXT" => Ok(PsValue::String(self.read_unicode_string()?)),
            "enum" => {
                let type_id = self.read_id()?;
                let value = self.read_id()?;
                Ok(PsValue::Enum { type_id, value })
            }
            "long" => Ok(PsValue::Integer(self.read_i32()?)),
            "comp" => Ok(PsValue::LargeInteger(self.read_i64()?)),
            "bool" => Ok(PsValue::Bool(self.read_bool()?)),
            "type" | "GlbC" => {
                let name = self.read_unicode_string()?;
                let class_id = self.read_id()?;
                Ok(PsValue::Class { name, class_id })
            }
            "obj " => {
                let count = self.read_u32()? as usize;
                let mut refs = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    let form = self.read_fourcc()?;
                    let item = match form.as_str() {
                        "prop" => PsReference::Property {
                            name: self.read_unicode_string()?,
                            class_id: self.read_id()?,
                            key_id: self.read_id()?,
                        },
                        "Clss" => PsReference::Class {
                            name: self.read_unicode_string()?,
                            class_id: self.read_id()?,
                        },
                        "Enmr" => PsReference::Enumerated {
                            name: self.read_unicode_string()?,
                            class_id: self.read_id()?,
                            type_id: self.read_id()?,
                            value: self.read_id()?,
                        },
                        "rele" => PsReference::Offset {
                            name: self.read_unicode_string()?,
                            class_id: self.read_id()?,
                            offset: self.read_i32()?,
                        },
                        "Idnt" => PsReference::Identifier {
                            name: self.read_unicode_string()?,
                            class_id: self.read_id()?,
                            id: self.read_i32()?,
                        },
                        "indx" => PsReference::Index {
                            name: self.read_unicode_string()?,
                            class_id: self.read_id()?,
                            index: self.read_i32()?,
                        },
                        "name" => PsReference::Name {
                            name: self.read_unicode_string()?,
                            class_id: self.read_id()?,
                            value: self.read_unicode_string()?,
                        },
                        other => {
                            return Err(self.err(format!("unknown obj reference form '{other}'")));
                        }
                    };
                    refs.push(item);
                }
                Ok(PsValue::Reference(refs))
            }
            "alis" => {
                let len = self.read_u32()? as usize;
                Ok(PsValue::Alias(self.read_bytes(len)?.to_vec()))
            }
            "tdta" => {
                let len = self.read_u32()? as usize;
                Ok(PsValue::RawData(self.read_bytes(len)?.to_vec()))
            }
            "Pth " => {
                let len = self.read_u32()? as usize;
                Ok(PsValue::PathData(self.read_bytes(len)?.to_vec()))
            }
            "ObAr" => {
                let item_count = self.read_u32()?;
                let _name = self.read_unicode_string()?;
                let class_id = self.read_id()?;
                let field_count = self.read_u32()? as usize;
                let mut fields = BTreeMap::new();
                for _ in 0..field_count {
                    let key = self.read_id()?;
                    let ft = self.read_fourcc()?;
                    if ft == "UnFl" {
                        let unit = self.read_fourcc()?;
                        let n = self.read_u32()? as usize;
                        let mut vals = Vec::with_capacity(n.min(65_536));
                        for _ in 0..n {
                            vals.push(self.read_f64()?);
                        }
                        fields.insert(key, (unit, vals));
                    } else {
                        return Err(self.err(format!("unsupported ObAr field type '{ft}'")));
                    }
                }
                Ok(PsValue::ObjectArray {
                    class_id,
                    item_count,
                    fields,
                })
            }
            other => Err(self.err(format!("unsupported descriptor OSType '{other}'"))),
        }
    }
}
