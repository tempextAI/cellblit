//! Counting-allocator regression and memory-release tests (
//! ).
//!
//! Uses a process-global `CountingAlloc` wrapper around `std::alloc::System` so
//! every allocation count and byte total is a real runtime measurement.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::color::Rgba;
use cellblit::highlight::{SyntaxStyleRegistry, Theme};
use cellblit::renderer::{BufferDiff, Renderer};
use cellblit::retained::{ScrollbackCommit, ScrollbackQueue};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::{EditBuffer, EditorView};

struct CountingAlloc;

static TRACKING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
static DEALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static TEST_SERIAL: Mutex<()> = Mutex::new(());

thread_local! {
    static MEASURING_THIS_THREAD: Cell<bool> = const { Cell::new(false) };
}

#[inline]
fn is_tracking_this_thread() -> bool {
    TRACKING.load(Ordering::Relaxed) && MEASURING_THIS_THREAD.try_with(Cell::get).unwrap_or(false)
}

// SAFETY: Delegates all allocation and deallocation directly to `std::alloc::System`
// while atomically updating measurement counters when tracking is active on the
// calling thread.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if is_tracking_this_thread() {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        // SAFETY: Forwarding unchanged `layout` to the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if is_tracking_this_thread() {
            DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwarding unchanged `(ptr, layout)` to the system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if is_tracking_this_thread() {
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        }
        // SAFETY: Forwarding unchanged arguments to the system allocator.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[derive(Clone, Copy, Debug)]
struct AllocSnapshot {
    allocs: usize,
    bytes: usize,
    deallocs: usize,
}

struct TrackingGuard;

impl Drop for TrackingGuard {
    fn drop(&mut self) {
        TRACKING.store(false, Ordering::SeqCst);
        let _ = MEASURING_THIS_THREAD.try_with(|flag| flag.set(false));
    }
}

fn measure_allocs<T>(f: impl FnOnce() -> T) -> (T, AllocSnapshot) {
    ALLOC_COUNT.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    DEALLOC_COUNT.store(0, Ordering::SeqCst);
    MEASURING_THIS_THREAD.with(|flag| flag.set(true));
    TRACKING.store(true, Ordering::SeqCst);
    let guard = TrackingGuard;
    let out = f();
    drop(guard);
    let snap = AllocSnapshot {
        allocs: ALLOC_COUNT.load(Ordering::SeqCst),
        bytes: ALLOC_BYTES.load(Ordering::SeqCst),
        deallocs: DEALLOC_COUNT.load(Ordering::SeqCst),
    };
    (out, snap)
}

#[derive(Clone)]
struct SharedSink(Arc<Mutex<Vec<u8>>>);

impl Write for SharedSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn draw_scroll_frame(buf: &mut OptimizedBuffer, offset: usize) {
    buf.clear(Rgba::BLACK);
    let style = Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK);
    for row in 0..buf.height() {
        let line_id = offset + row as usize;
        // Write ASCII directly without formatting into a heap String.
        let mut digits = [b' '; 24];
        let prefix = b"row-";
        digits[..4].copy_from_slice(prefix);
        let mut n = line_id;
        let mut pos = 12;
        if n == 0 {
            digits[pos] = b'0';
            pos += 1;
        } else {
            let mut tmp = [0u8; 20];
            let mut len = 0;
            while n > 0 {
                tmp[len] = b'0' + (n % 10) as u8;
                n /= 10;
                len += 1;
            }
            for i in (0..len).rev() {
                digits[pos] = tmp[i];
                pos += 1;
            }
        }
        if let Ok(text) = std::str::from_utf8(&digits[..pos]) {
            buf.draw_text(0, row, text, style);
        }
    }
}

#[test]
fn steady_state_scroll_present_avoids_per_frame_heap_allocs() -> Result<(), String> {
    let _guard = TEST_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // Negative control: confirm CountingAlloc records deliberate heap allocations.
    let (_v, neg_snap) = measure_allocs(|| {
        let mut v = Vec::<u8>::with_capacity(128);
        v.push(42);
        v
    });
    assert!(
        neg_snap.allocs >= 1 && neg_snap.bytes >= 128,
        "negative control failed: CountingAlloc missed deliberate allocation ({neg_snap:?})"
    );

    let sink_buf = Arc::new(Mutex::new(Vec::with_capacity(256 * 1024)));
    let sink = SharedSink(Arc::clone(&sink_buf));
    let mut renderer = Renderer::new_unmanaged_with_writer(80, 24, Box::new(sink))
        .map_err(|err| format!("renderer creation failed: {err}"))?;
    renderer.set_scroll_optimization(true);
    renderer.capabilities_mut().supports_line_edit = true;

    // Warm up initial frame plus two scrolled frames so reusable scratch buffers grow once.
    for step in 0..3 {
        draw_scroll_frame(renderer.buffer(), step);
        renderer
            .present()
            .map_err(|err| format!("warmup present {step} failed: {err}"))?;
    }
    sink_buf
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();

    let (present_res, snap) = measure_allocs(|| -> io::Result<()> {
        for step in 3..23 {
            draw_scroll_frame(renderer.buffer(), step);
            renderer.present()?;
        }
        Ok(())
    });
    present_res.map_err(|err| format!("steady-state scroll present failed: {err}"))?;

    let emitted_empty = sink_buf
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_empty();
    assert!(
        !emitted_empty,
        "expected ANSI output during 20 scrolled frames"
    );
    eprintln!(
        "ALLOC_METRIC scroll_present_20x: allocs={} bytes={} deallocs={}",
        snap.allocs, snap.bytes, snap.deallocs
    );
    assert_eq!(
        snap.allocs, 0,
        "expected 0 steady-state heap allocations across 20 scrolled presents, measured {snap:?}"
    );
    Ok(())
}

#[test]
fn editor_view_steady_state_render_eliminates_per_line_heap_allocs() -> Result<(), String> {
    let _guard = TEST_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let mut doc = String::new();
    for i in 0..200 {
        doc.push_str(&format!(
            "fn item_{i:03}(value: usize) -> usize {{ value + {i} }}\n"
        ));
    }
    let mut editor = EditorView::new(EditBuffer::with_text(&doc));
    editor.set_line_numbers(true);
    editor
        .edit_buffer_mut()
        .highlighted_buffer_mut()
        .set_theme(Theme::dark_ink());

    let mut out = OptimizedBuffer::new(120, 40);
    // Negative control: cold first render builds the layout cache and allocates.
    let ((), cold_snap) = measure_allocs(|| {
        editor.render_to(&mut out, 0, 0, 120, 40);
    });
    assert!(
        cold_snap.allocs >= 1,
        "negative control failed: expected cold render to build layout cache ({cold_snap:?})"
    );
    let expected_first_char = out
        .get(editor.gutter_width(), 0)
        .and_then(|cell| cell.content.as_char());
    assert_eq!(expected_first_char, Some('f'));

    let ((), snap) = measure_allocs(|| {
        for _ in 0..20 {
            editor.render_to(&mut out, 0, 0, 120, 40);
        }
    });
    eprintln!(
        "ALLOC_METRIC editor_render_20x: allocs={} bytes={} deallocs={}",
        snap.allocs, snap.bytes, snap.deallocs
    );
    assert_eq!(
        snap.allocs, 0,
        "expected 0 steady-state heap allocations across 20 EditorView renders, measured {snap:?}"
    );
    let post_first_char = out
        .get(editor.gutter_width(), 0)
        .and_then(|cell| cell.content.as_char());
    assert_eq!(post_first_char, Some('f'));
    Ok(())
}

#[test]
fn syntax_style_merge_cache_hit_is_zero_alloc() -> Result<(), String> {
    let _guard = TEST_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let mut reg = SyntaxStyleRegistry::new();
    reg.register(
        "keyword",
        Style::fg(Rgba::from_rgb_hex(0x3aa99f)).with_bold(),
    );
    reg.register("italic", Style::NONE.with_italic());

    // Negative control: cache miss allocates key entry.
    let (primed, miss_snap) = measure_allocs(|| reg.merge_styles(&["keyword", "italic"]));
    assert!(
        primed
            .attributes
            .contains(TextAttributes::BOLD | TextAttributes::ITALIC)
    );
    assert!(
        miss_snap.allocs >= 1,
        "negative control failed: expected cache miss to allocate ({miss_snap:?})"
    );

    let (hit, hit_snap) = measure_allocs(|| {
        let mut last = primed;
        for _ in 0..500 {
            last = reg.merge_styles(&["keyword", "italic"]);
        }
        last
    });
    assert_eq!(hit, primed);
    eprintln!(
        "ALLOC_METRIC syntax_merge_hit_500x: allocs={} bytes={} deallocs={}",
        hit_snap.allocs, hit_snap.bytes, hit_snap.deallocs
    );
    assert_eq!(
        hit_snap.allocs, 0,
        "expected 0 heap allocations across 500 merge_styles cache hits, measured {hit_snap:?}"
    );
    Ok(())
}

#[test]
fn diff_and_scrollback_release_excess_capacity_after_bursts() -> Result<(), String> {
    let _guard = TEST_SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // 1. BufferDiff::shrink_to releases post-burst capacity.
    let old_big = OptimizedBuffer::new(200, 60);
    let mut new_big = OptimizedBuffer::new(200, 60);
    new_big.clear(Rgba::from_rgb_hex(0x100f0f));
    let mut diff = BufferDiff::with_capacity(64);
    diff.compute_into(&old_big, &new_big)
        .map_err(|err| format!("big diff failed: {err}"))?;
    let peak_cap = diff.changed_cells.capacity();
    assert!(
        peak_cap >= 12_000,
        "expected big diff capacity >= 12000, got {peak_cap}"
    );

    diff.clear();
    diff.shrink_to(1024);
    assert!(
        diff.changed_cells.capacity() <= 1024,
        "expected BufferDiff::shrink_to(1024) to release excess capacity, got {}",
        diff.changed_cells.capacity()
    );

    // 2. ScrollbackQueue releases excess VecDeque capacity after drain/clear.
    let mut queue = ScrollbackQueue::new();
    for _ in 0..512 {
        queue.push(ScrollbackCommit::new(
            OptimizedBuffer::new(16, 1),
            None,
            None,
            None,
        ));
    }
    let peak_q_len = queue.len();
    assert_eq!(peak_q_len, 512);
    let (drained, drain_snap) = measure_allocs(|| queue.drain());
    assert_eq!(drained.len(), 512);
    assert!(queue.is_empty());
    assert!(
        drain_snap.deallocs >= 1,
        "expected ScrollbackQueue::drain to release oversized VecDeque capacity ({drain_snap:?})"
    );
    drop(drained);
    queue.push(ScrollbackCommit::new(
        OptimizedBuffer::new(16, 1),
        None,
        None,
        None,
    ));
    assert_eq!(queue.len(), 1);
    queue.clear();
    assert!(queue.is_empty());
    Ok(())
}
