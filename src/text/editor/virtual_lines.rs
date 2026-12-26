use super::{EditorView, TextBufferView, VirtualLine};

impl EditorView {
    /// Run `operation` against a `TextBufferView` backed by this editor's
    /// carried `ViewLineCache`, returning the cache afterwards so repeated
    /// visual queries reuse the wrapped line layout.
    pub(super) fn with_cached_view<'a, R>(
        &'a self,
        text_width: u32,
        viewport_height: u32,
        operation: impl FnOnce(&TextBufferView<'a>) -> R,
    ) -> R {
        let cache = std::mem::take(&mut *self.line_cache.borrow_mut());
        let view = self
            .text_view(text_width, viewport_height)
            .with_line_cache(cache);
        let result = operation(&view);
        *self.line_cache.borrow_mut() = view.take_line_cache();
        result
    }

    /// Run `operation` against the cached virtual lines for `text_width`.
    pub(super) fn with_virtual_lines<R>(
        &self,
        text_width: u32,
        viewport_height: u32,
        operation: impl FnOnce(&[VirtualLine]) -> R,
    ) -> R {
        self.with_cached_view(text_width, viewport_height, |view| {
            view.with_virtual_lines(operation)
        })
    }

    /// Find the virtual line index for a byte offset using binary search,
    /// handling cursor at newline and soft-wrap continuation boundaries.
    pub(super) fn find_vline_index(vlines: &[VirtualLine], byte_offset: usize) -> usize {
        if vlines.is_empty() {
            return 0;
        }
        let last = vlines.len() - 1;
        let mut lo = 0usize;
        let mut hi = last;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let vline = &vlines[mid];
            let skip = byte_offset > vline.byte_end
                || (byte_offset == vline.byte_end
                    && vlines[mid + 1].source_line == vline.source_line);
            if skip {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}
