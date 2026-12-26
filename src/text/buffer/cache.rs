use super::{Style, StyleRun, StyledSegment, TextBuffer};

impl TextBuffer {
    pub(super) fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn bump_text_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.text_revision = self.text_revision.wrapping_add(1);
    }

    pub(super) fn refresh_style_cache(&self) {
        let needs_refresh = self.style_cache.borrow().revision != self.revision;
        if !needs_refresh {
            return;
        }

        let runs = if self.highlight_layers.is_empty() {
            Self::build_style_runs(self.default_style, &self.segments)
        } else {
            super::layers::build_layered_style_runs(
                self.default_style,
                self.rope.len_bytes(),
                &self.segments,
                &self.highlight_layers,
                &self.capture_groups,
                self.syntax_styles.as_deref(),
                self.capture_theme.as_ref(),
                self.capture_theme_first,
            )
        };
        *self.style_cache.borrow_mut() = StyleLookupCache {
            revision: self.revision,
            runs,
        };
    }

    // Build style runs by sweeping segment boundaries with an active set,
    // rather than rescanning every segment at each boundary window. The old
    // form was O(S^2) in styled segments and rebuilt on every edit frame
    //. Runs are identical, including the priority
    // staircase merge in original vector order and the treatment of empty
    // (zero-width) segments.
    pub(super) fn build_style_runs(
        default_style: Style,
        segments: &[StyledSegment],
    ) -> Vec<StyleRun> {
        if segments.is_empty() {
            return Vec::new();
        }
        use std::collections::BTreeMap;

        let mut boundaries = Vec::with_capacity(segments.len().saturating_mul(2));
        let mut starts: Vec<(usize, usize)> = Vec::with_capacity(segments.len());
        let mut ends: Vec<(usize, usize)> = Vec::with_capacity(segments.len());
        let mut empties: Vec<usize> = Vec::new();
        for (i, seg) in segments.iter().enumerate() {
            if seg.is_empty() {
                // Zero-width segments create no boundary but the previous fold
                // still merged their style into the run strictly containing
                // their point; preserved below via `empty_in`.
                empties.push(i);
                continue;
            }
            boundaries.push(seg.range.start);
            boundaries.push(seg.range.end);
            starts.push((seg.range.start, i));
            ends.push((seg.range.end, i));
        }

        boundaries.sort_unstable();
        boundaries.dedup();
        starts.sort_unstable();
        ends.sort_unstable();

        // Map each empty segment to the window whose open interval strictly
        // contains its point (start < p < end), matching the old overlap test.
        // A point on a boundary or outside the covered range belongs to none.
        let mut empty_in: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &i in &empties {
            let p = segments[i].range.start; // == range.end for an empty segment
            if let Err(pos) = boundaries.binary_search(&p) {
                if pos >= 1 && pos < boundaries.len() {
                    empty_in.entry(pos - 1).or_default().push(i);
                }
            }
        }

        let mut runs = Vec::with_capacity(boundaries.len().saturating_sub(1));
        let mut active: Vec<usize> = Vec::new();
        let mut covering: Vec<usize> = Vec::new();
        let mut start_cursor = 0usize;
        let mut end_cursor = 0usize;

        for (w, window) in boundaries.windows(2).enumerate() {
            let start = window[0];
            let end = window[1];

            // Segments ending at `start` leave before this window; segments
            // starting at `start` enter it.
            while let Some(&(_, idx)) = ends.get(end_cursor).filter(|&&(pos, _)| pos == start) {
                if let Ok(pos) = active.binary_search(&idx) {
                    active.remove(pos);
                }
                end_cursor += 1;
            }
            while let Some(&(_, idx)) = starts.get(start_cursor).filter(|&&(pos, _)| pos == start) {
                if let Err(pos) = active.binary_search(&idx) {
                    active.insert(pos, idx);
                }
                start_cursor += 1;
            }
            if start >= end {
                continue;
            }

            let mut style = default_style;
            let mut max_priority = 0u8;
            match empty_in.get(&w) {
                None => {
                    for &i in &active {
                        let seg = &segments[i];
                        if seg.priority >= max_priority {
                            style = style.merge(seg.style);
                            max_priority = seg.priority;
                        }
                    }
                }
                Some(es) => {
                    // Fold active (non-empty) and this window's empty segments
                    // together in ascending index (original vector) order.
                    covering.clear();
                    covering.extend_from_slice(&active);
                    covering.extend_from_slice(es);
                    covering.sort_unstable();
                    for &i in &covering {
                        let seg = &segments[i];
                        if seg.priority >= max_priority {
                            style = style.merge(seg.style);
                            max_priority = seg.priority;
                        }
                    }
                }
            }

            runs.push(StyleRun {
                range: start..end,
                style,
            });
        }

        runs
    }
}

#[derive(Clone, Debug)]
struct MemEntry {
    data: String,
    owned: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct MemRegistry {
    entries: Vec<Option<MemEntry>>,
    free_list: Vec<u32>,
}

impl MemRegistry {
    pub(super) fn register(&mut self, data: &str, owned: bool) -> u32 {
        if let Some(id) = self.free_list.pop() {
            let idx = (id - 1) as usize;
            self.entries[idx] = Some(MemEntry {
                data: data.to_string(),
                owned,
            });
            return id;
        }

        self.entries.push(Some(MemEntry {
            data: data.to_string(),
            owned,
        }));
        self.entries.len() as u32
    }

    pub(super) fn replace(&mut self, id: u32, data: &str, owned: bool) {
        if id == 0 {
            return;
        }
        let idx = id.saturating_sub(1) as usize;
        if let Some(slot) = self.entries.get_mut(idx) {
            if let Some(existing) = slot {
                existing.data.clear();
                existing.data.push_str(data);
                existing.owned = owned;
            } else {
                *slot = Some(MemEntry {
                    data: data.to_string(),
                    owned,
                });
            }
        }
    }

    pub(super) fn get(&self, id: u32) -> Option<&str> {
        if id == 0 {
            return None;
        }
        let idx = id.saturating_sub(1) as usize;
        self.entries
            .get(idx)
            .and_then(|entry| entry.as_ref().map(|m| m.data.as_str()))
    }

    pub(super) fn unregister(&mut self, id: u32) -> bool {
        if id == 0 {
            return false;
        }
        let idx = id.saturating_sub(1) as usize;
        let Some(slot) = self.entries.get_mut(idx) else {
            return false;
        };
        if slot.take().is_some() {
            self.free_list.push(id);
            if self.free_list.len() == self.entries.len() {
                self.clear();
            }
            true
        } else {
            false
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.free_list.clear();
        if self.entries.capacity() > 64 {
            self.entries = Vec::new();
        }
        if self.free_list.capacity() > 64 {
            self.free_list = Vec::new();
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct StyleLookupCache {
    pub(super) revision: u64,
    pub(super) runs: Vec<StyleRun>,
}
