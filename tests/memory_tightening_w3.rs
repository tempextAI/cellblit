//! Behavioral regression tests for Memory Tightening Wave 3:
//! - `SyntaxStyleRegistry::merged` cache stays bounded under high-cardinality keys
//! - `SyntaxStyleRegistry::register` does not orphan old `SyntaxStyle` entries on re-registration
//! - `EditorView::visual_cursor` / `virtual_line_count` do not clone the document-sized `LineCache`
//! - `AnsiWriter::move_cursor` performs zero heap allocations for horizontal cursor planning

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell as StdCell;

use cellblit::ansi::AnsiWriter;
use cellblit::color::Rgba;
use cellblit::highlight::SyntaxStyleRegistry;
use cellblit::style::Style;
use cellblit::text::{EditBuffer, EditorView, WrapMode};

struct CountingAllocator;

thread_local! {
    static TRACK: StdCell<bool> = const { StdCell::new(false) };
    static ALLOC_COUNT: StdCell<usize> = const { StdCell::new(0) };
    static ALLOC_BYTES: StdCell<usize> = const { StdCell::new(0) };
}

// SAFETY: delegates directly to `System` while tracking thread-local allocations.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK.with(|active| {
            if active.get() {
                ALLOC_COUNT.with(|c| c.set(c.get().saturating_add(1)));
                ALLOC_BYTES.with(|b| b.set(b.get().saturating_add(layout.size())));
            }
        });
        // SAFETY: Caller upholds the `GlobalAlloc::alloc` layout contract; delegates to `System`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller passes a pointer and layout obtained from `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator;

fn count_allocs<F: FnOnce() -> R, R>(f: F) -> (R, usize, usize) {
    ALLOC_COUNT.with(|c| c.set(0));
    ALLOC_BYTES.with(|b| b.set(0));
    TRACK.with(|a| a.set(true));
    let res = f();
    TRACK.with(|a| a.set(false));
    (
        res,
        ALLOC_COUNT.with(StdCell::get),
        ALLOC_BYTES.with(StdCell::get),
    )
}

/// `SyntaxStyleRegistry::merge_styles` cache must stay bounded instead of
/// growing forever on high-cardinality key combinations, and re-registering
/// a name via `register()` must not orphan previous `SyntaxStyle` records.
#[test]
fn t1_syntax_style_registry_bounds_merged_cache_and_avoids_register_orphans() {
    let mut reg = SyntaxStyleRegistry::new();
    for i in 0..200 {
        let _id = reg.register("keyword", Style::fg(Rgba::from_rgb_u8(i as u8, 10, 20)));
    }
    assert_eq!(
        reg.len(),
        1,
        "re-registering the same name via register() must not leave orphaned SyntaxStyle entries"
    );

    // Populate 6,000 distinct merged-style keys: cache must stay bounded <= 4,096.
    for i in 0..6_000 {
        let name = format!("dyn_key_{i}");
        let _merged = reg.merge_styles(&[name.as_str()]);
    }
    assert!(
        reg.get_cache_size() <= 4_096,
        "merged style cache grew unbounded to {} entries",
        reg.get_cache_size()
    );
}

/// `EditorView::virtual_line_count` and `visual_cursor` must borrow the warm
/// `ViewLineCache` without deep-cloning the document-sized line vectors.
#[test]
fn t2_editor_view_queries_do_not_clone_line_cache() {
    let mut text = String::new();
    for i in 0..2_000 {
        text.push_str(&format!(
            "Line {i:04}: some wrapped sample text for cache sizing.\n"
        ));
    }
    let mut edit = EditBuffer::with_text(&text);
    edit.goto_line(1_000);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Word);

    // Warm the cache once.
    let mut buf = cellblit::buffer::OptimizedBuffer::new(40, 20);
    view.render_to(&mut buf, 0, 0, 40, 20);

    // Queries on a warm cache must not clone the 2,000-line Vecs (which would
    // allocate tens of KiB per call).
    let (count, _allocs, bytes) = count_allocs(|| view.virtual_line_count(40, 20));
    assert!(count >= 2_000);
    assert!(
        bytes < 4_096,
        "virtual_line_count allocated {bytes} bytes on a warm cache (expected < 4,096)"
    );

    let (vc, _allocs2, bytes2) = count_allocs(|| view.visual_cursor(40, 20));
    assert_eq!(vc.logical_row, 1_000);
    assert!(
        bytes2 < 4_096,
        "visual_cursor allocated {bytes2} bytes on a warm cache (expected < 4,096)"
    );
}

/// `AnsiWriter::move_cursor` must plan horizontal cursor moves on the stack
/// with zero heap allocations once the encode buffer has room.
#[test]
fn t3_ansi_writer_move_cursor_performs_zero_heap_allocations() -> std::io::Result<()> {
    let mut out = Vec::with_capacity(4096);
    let mut writer = AnsiWriter::new(&mut out);
    writer.move_cursor(0, 0);
    assert_eq!(writer.buffer(), b"");

    let ((), allocs, bytes) = count_allocs(|| {
        for x in 1..40 {
            writer.move_cursor(0, x);
            writer.move_cursor(0, x.saturating_sub(1));
            writer.move_cursor(0, 0);
        }
    });
    assert_eq!(
        allocs, 0,
        "AnsiWriter::move_cursor performed {allocs} heap allocations ({bytes} bytes)"
    );
    assert_eq!(
        bytes, 0,
        "AnsiWriter::move_cursor allocated {bytes} bytes on the heap"
    );
    assert_eq!(writer.buffer().len(), 263);
    assert_eq!(
        writer.buffer().get(..11),
        Some(b"\x1b[1C\r\x1b[2C\x08\r".as_slice())
    );
    assert_eq!(
        writer.buffer().get(256..),
        Some(b"\x1b[39C\x08\r".as_slice())
    );

    writer.flush()?;
    assert_eq!(writer.buffer(), b"");
    assert_eq!(out.len(), 263);
    Ok(())
}
