use std::collections::VecDeque;

use super::EditExtmark;

/// An edit operation for undo/redo.
#[derive(Clone, Debug)]
pub(super) enum EditOp {
    Insert { offset: usize, text: String },
    Delete { offset: usize, text: String },
}

impl EditOp {
    pub(super) fn invert(&self) -> Self {
        match self {
            Self::Insert { offset, text } => Self::Delete {
                offset: *offset,
                text: text.clone(),
            },
            Self::Delete { offset, text } => Self::Insert {
                offset: *offset,
                text: text.clone(),
            },
        }
    }
}

/// Default maximum number of undo groups to retain.
pub(super) const DEFAULT_MAX_HISTORY_DEPTH: usize = 1000;

/// One committed or in-progress undo/redo group carrying both text operations
/// and the extmark snapshots needed to restore marks with their original IDs
/// (GH #80 / upstream PRs #2094, #2104).
#[derive(Clone, Debug, Default)]
pub(super) struct HistoryEntry {
    pub(super) ops: Vec<EditOp>,
    /// Marks before the first op in this group ran (`None` when the buffer had
    /// no marks so plain edits allocate nothing, PR #2111).
    pub(super) marks_before: Option<Vec<EditExtmark>>,
    /// Marks after this group ran, populated when pushed onto the redo stack.
    pub(super) marks_after: Option<Vec<EditExtmark>>,
}

/// Edit history for undo/redo with bounded memory usage.
#[derive(Clone, Debug)]
pub(super) struct History {
    // A VecDeque so `commit` can drop the oldest group with `pop_front`
    // (O(1)) instead of `Vec::drain` shifting the whole saturated stack
    // down by one entry on every commit past `max_depth`.
    pub(super) undo_stack: VecDeque<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    current_group: Vec<EditOp>,
    current_marks_before: Option<Vec<EditExtmark>>,
    /// Maximum number of undo groups to retain. Oldest entries are dropped when exceeded.
    pub(super) max_depth: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            current_group: Vec::new(),
            current_marks_before: None,
            max_depth: DEFAULT_MAX_HISTORY_DEPTH,
        }
    }
}

impl History {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Create a history with a custom maximum depth.
    pub(super) fn with_max_depth(max_depth: usize) -> Self {
        Self {
            max_depth,
            ..Self::default()
        }
    }

    /// Record `marks` as the pre-edit snapshot when starting a new undo group.
    /// Plain buffers with empty `marks` perform no allocation (upstream PR #2111).
    pub(super) fn snapshot_marks_if_new_group(&mut self, marks: &[EditExtmark]) {
        if self.current_group.is_empty() {
            self.current_marks_before = (!marks.is_empty()).then(|| marks.to_vec());
        }
    }

    pub(super) fn push(&mut self, op: EditOp) {
        self.current_group.push(op);
        if self.redo_stack.capacity() > 64 {
            self.redo_stack = Vec::new();
        } else {
            self.redo_stack.clear();
        }
    }

    pub(super) fn commit(&mut self) {
        if self.current_group.is_empty() {
            self.current_marks_before = None;
        } else {
            self.undo_stack.push_back(HistoryEntry {
                ops: std::mem::take(&mut self.current_group),
                marks_before: self.current_marks_before.take(),
                marks_after: None,
            });
            // Enforce depth limit by dropping the oldest entries.
            while self.undo_stack.len() > self.max_depth {
                self.undo_stack.pop_front();
            }
        }
    }

    pub(super) fn pop_undo(&mut self) -> Option<HistoryEntry> {
        self.commit();
        self.undo_stack.pop_back()
    }

    pub(super) fn push_redo(&mut self, entry: HistoryEntry) {
        self.redo_stack.push(entry);
    }

    pub(super) fn pop_redo(&mut self) -> Option<HistoryEntry> {
        self.redo_stack.pop()
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty() || !self.current_group.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub(super) fn clear(&mut self) {
        if self.undo_stack.capacity() > 64 {
            self.undo_stack = VecDeque::new();
        } else {
            self.undo_stack.clear();
        }
        if self.redo_stack.capacity() > 64 {
            self.redo_stack = Vec::new();
        } else {
            self.redo_stack.clear();
        }
        if self.current_group.capacity() > 64 {
            self.current_group = Vec::new();
        } else {
            self.current_group.clear();
        }
        self.current_marks_before = None;
    }
}
