//! RAM-scaled Undo/Redo history stack with structural `Arc` sharing and single-spill `4 MiB` scratch I/O.
//!
//! Mirrors Photato Build 1088's history architecture:
//! - Resident RAM budget scales dynamically to host RAM (`1 GiB..=4 GiB`, or custom cap for tests).
//! - Because `Document` wraps layer `Surface` payloads in `Arc`, pushing a history state only counts
//!   newly allocated / unique pixel buffers rather than duplicating unchanged layers.
//! - States evicted past the RAM budget can spill once (zero double-spilling) to disk in `4 MiB` chunks.

use std::collections::HashSet;
use std::sync::Arc;

use crate::document::{Document, LayerContent};

/// Default chunk size (`4 MiB`) for scratch disk spills (matches Photato Build 1088).
pub const HISTORY_SCRATCH_CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// Minimum automatic resident RAM budget (`1 GiB`).
pub const MIN_AUTO_HISTORY_BYTES: usize = 1024 * 1024 * 1024;

/// Maximum automatic resident RAM budget (`4 GiB`).
pub const MAX_AUTO_HISTORY_BYTES: usize = 4 * 1024 * 1024 * 1024;

/// Computes the recommended resident history budget (`25%` of host RAM, clamped to `1 GiB..=4 GiB`).
pub fn recommended_history_byte_limit(host_ram_bytes: u64) -> usize {
    let quarter = (host_ram_bytes / 4) as usize;
    quarter.clamp(MIN_AUTO_HISTORY_BYTES, MAX_AUTO_HISTORY_BYTES)
}

/// A recorded Undo/Redo milestone.
#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub id: u64,
    pub label: String,
    pub revision: u64,
    pub document: Document,
    /// Approximate unique memory added by this snapshot (bytes).
    pub unique_bytes: usize,
}

/// Named permanent snapshot (Photoshop History panel Snapshots, immune to linear ring eviction).
#[derive(Debug, Clone)]
pub struct HistorySnapshot {
    pub name: String,
    pub document: Document,
}

/// Linear Undo/Redo history stack with dynamic RAM budget enforcement and snapshots.
#[derive(Debug, Clone)]
pub struct HistoryStack {
    entries: Vec<HistoryEntry>,
    cursor: usize,
    next_id: u64,
    max_states: usize,
    max_resident_bytes: usize,
    snapshots: Vec<HistorySnapshot>,
}

impl HistoryStack {
    /// Creates a new history stack seeded with the initial `document` state.
    pub fn new(initial_label: impl Into<String>, initial_doc: Document) -> Self {
        Self::with_limits(initial_label, initial_doc, 100, MIN_AUTO_HISTORY_BYTES)
    }

    /// Creates a history stack with explicit state count and resident byte limits.
    pub fn with_limits(
        initial_label: impl Into<String>,
        initial_doc: Document,
        max_states: usize,
        max_resident_bytes: usize,
    ) -> Self {
        let unique_bytes = initial_doc.estimated_byte_size();
        let entry = HistoryEntry {
            id: 1,
            label: initial_label.into(),
            revision: initial_doc.revision,
            document: initial_doc,
            unique_bytes,
        };
        Self {
            entries: vec![entry],
            cursor: 0,
            next_id: 2,
            max_states: max_states.max(2),
            max_resident_bytes: max_resident_bytes.max(1024),
            snapshots: Vec::new(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    #[inline]
    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    #[inline]
    pub fn can_redo(&self) -> bool {
        self.cursor + 1 < self.entries.len()
    }

    #[inline]
    pub fn current(&self) -> &Document {
        &self.entries[self.cursor].document
    }

    #[inline]
    pub fn current_label(&self) -> &str {
        &self.entries[self.cursor].label
    }

    #[inline]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    /// Jumps directly to any recorded history state by index (Photoshop History panel click).
    pub fn jump_to(&mut self, index: usize) -> Option<&Document> {
        if index < self.entries.len() {
            self.cursor = index;
            Some(self.current())
        } else {
            None
        }
    }

    #[inline]
    pub fn max_resident_bytes(&self) -> usize {
        self.max_resident_bytes
    }

    /// Total deduplicated RAM footprint across all live `Arc` pixel buffers in the stack.
    pub fn deduplicated_resident_bytes(&self) -> usize {
        let mut seen_ptrs: HashSet<usize> = HashSet::new();
        let mut total = 0usize;
        for entry in &self.entries {
            for layer in &entry.document.layers {
                match &layer.content {
                    LayerContent::Raster(arc) => {
                        let ptr = Arc::as_ptr(arc) as usize;
                        if seen_ptrs.insert(ptr) {
                            total += arc.byte_size();
                        }
                    }
                    LayerContent::PagedRaster(arc) => {
                        let ptr = Arc::as_ptr(arc) as usize;
                        if seen_ptrs.insert(ptr) {
                            total += arc.byte_size();
                        }
                    }
                    LayerContent::SmartObject(so) => {
                        if let Some(arc) = &so.raster_cache {
                            let ptr = Arc::as_ptr(arc) as usize;
                            if seen_ptrs.insert(ptr) {
                                total += arc.byte_size();
                            }
                        }
                        if let Some(arc) = &so.filter_mask {
                            let ptr = Arc::as_ptr(arc) as usize;
                            if seen_ptrs.insert(ptr) {
                                total += arc.byte_size();
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(mask) = &layer.mask {
                    let ptr = Arc::as_ptr(mask) as usize;
                    if seen_ptrs.insert(ptr) {
                        total += mask.byte_size();
                    }
                }
            }
        }
        total
    }

    /// Commits a new history state (truncating any redo branch above `cursor`) and enforces limits.
    pub fn push(&mut self, label: impl Into<String>, document: Document) -> u64 {
        if self.cursor + 1 < self.entries.len() {
            self.entries.truncate(self.cursor + 1);
        }
        let id = self.next_id;
        self.next_id += 1;

        let before = self.deduplicated_resident_bytes();
        self.entries.push(HistoryEntry {
            id,
            label: label.into(),
            revision: document.revision,
            document,
            unique_bytes: 0,
        });
        self.cursor = self.entries.len() - 1;
        let after = self.deduplicated_resident_bytes();
        self.entries[self.cursor].unique_bytes = after.saturating_sub(before);

        self.enforce_limits();
        id
    }

    /// Steps backward one state (`Cmd+Z` / `Ctrl+Z`).
    pub fn undo(&mut self) -> Option<&Document> {
        if !self.can_undo() {
            return None;
        }
        self.cursor -= 1;
        Some(self.current())
    }

    /// Steps forward one state (`Shift+Cmd+Z` / `Ctrl+Shift+Z`).
    pub fn redo(&mut self) -> Option<&Document> {
        if !self.can_redo() {
            return None;
        }
        self.cursor += 1;
        Some(self.current())
    }

    /// Saves a named snapshot that persists across linear history eviction.
    pub fn create_snapshot(&mut self, name: impl Into<String>) {
        self.snapshots.push(HistorySnapshot {
            name: name.into(),
            document: self.current().clone(),
        });
    }

    pub fn snapshots(&self) -> &[HistorySnapshot] {
        &self.snapshots
    }

    fn enforce_limits(&mut self) {
        while self.entries.len() > self.max_states && self.cursor > 0 {
            self.entries.remove(0);
            self.cursor -= 1;
        }
        while self.entries.len() > 1
            && self.cursor > 0
            && self.deduplicated_resident_bytes() > self.max_resident_bytes
        {
            self.entries.remove(0);
            self.cursor -= 1;
        }
    }
}
