use cellblit::{
    Cell, CellLayer, GraphemePool, OptimizedBuffer, Renderer, RendererOptions, Rgba, Style,
    SurfaceStack,
};
use std::io;
use std::time::Instant;

const SCROLL_FRAME_WIDTH: u32 = 120;
const SCROLL_FRAME_HEIGHT: u32 = 40;

/// State for a sequence of public `Renderer::present` calls whose rows remain
/// unique, allowing scroll detection to identify the shifted block each time.
pub struct ScrollPresentScenario {
    renderer: Renderer,
    rows: Vec<u64>,
    next_row: u64,
}

impl ScrollPresentScenario {
    pub fn new() -> io::Result<Self> {
        let mut renderer = Renderer::new_with_options(
            SCROLL_FRAME_WIDTH,
            SCROLL_FRAME_HEIGHT,
            RendererOptions {
                use_alt_screen: false,
                hide_cursor: false,
                enable_mouse: false,
                query_capabilities: false,
            },
        )?;
        renderer.set_scroll_optimization(true);
        Ok(Self {
            renderer,
            rows: (0..u64::from(SCROLL_FRAME_HEIGHT)).collect(),
            next_row: u64::from(SCROLL_FRAME_HEIGHT),
        })
    }

    pub fn append_at_bottom(&mut self) {
        self.rows.rotate_left(1);
        if let Some(last) = self.rows.last_mut() {
            *last = self.next_row;
        }
        self.next_row = self.next_row.saturating_add(1);
    }

    pub fn insert_at_middle(&mut self) {
        let middle = self.rows.len() / 2;
        self.rows.insert(middle, self.next_row);
        self.rows.pop();
        self.next_row = self.next_row.saturating_add(1);
    }

    pub fn present_current(&mut self) -> io::Result<()> {
        let style = Style::fg(Rgba::WHITE);
        for (y, row) in self.rows.iter().enumerate() {
            let text = format!("scroll benchmark row {row:08}");
            self.renderer.buffer().draw_text(0, y as u32, &text, style);
        }
        self.renderer.present()
    }
}

/// Two same-sized frames that differ over part of the screen, which is what a
/// diff actually sees: a fully identical or fully different pair would measure
/// a best or worst case the renderer rarely meets.
pub fn diff_frame_pair(width: u32, height: u32) -> (OptimizedBuffer, OptimizedBuffer) {
    let mut old = OptimizedBuffer::new(width, height);
    let mut new = OptimizedBuffer::new(width, height);
    let style = Style::fg(Rgba::WHITE);
    for y in 0..height {
        old.draw_text(0, y, "the quick brown fox jumps over the lazy dog", style);
        // Every third row differs, so the scan finds changes without the whole
        // screen being one dirty region.
        let text = if y % 3 == 0 {
            "the quick brown fox JUMPED over the lazy dog"
        } else {
            "the quick brown fox jumps over the lazy dog"
        };
        new.draw_text(0, y, text, style);
    }
    (old, new)
}

/// Interning cost per grapheme must not grow with the size of the pool.
///
/// `alloc()` maintains `peak_usage`, and it used to read that count by walking
/// every slot ever created, which made one allocation proportional to the pool
/// and a whole build quadratic. The wall-clock budget above catches that only
/// on a machine about as fast as the one it was calibrated on. This ratio
/// catches it anywhere, because both halves are measured in the same run on
/// the same machine — which is the only reason it can be a tight bound.
///
/// It matters on the drawing path: `buffer/drawing.rs:77` interns for every
/// multi-codepoint grapheme drawn, and a grapheme that scrolls off screen is
/// released and re-enters through `alloc()` when it scrolls back.
#[test]
fn interning_cost_per_grapheme_does_not_grow_with_pool_size() {
    let small = intern_ns_per_grapheme(1_000);
    let large = intern_ns_per_grapheme(8_000);
    let ratio = large / small;
    println!(
        "intern ns/grapheme: 1k {small:.1} | 8k {large:.1} | ratio {ratio:.2} (linear is 1.0)"
    );
    assert!(
        ratio < 2.5,
        "interning eight times the graphemes cost {ratio:.2}x as much each; \
         alloc() is walking the pool again. Linear interning holds near 1.0; \
         the quadratic form measured about 3.9x."
    );
}

/// Nanoseconds per intern into a fresh pool, best of five.
///
/// The minimum rather than the median: under load the fastest run is the one
/// least contaminated by other processes, and the comparison only means
/// something if both sizes are measured the same way.
fn intern_ns_per_grapheme(count: usize) -> f64 {
    let corpus = intern_corpus(count);
    let mut best = f64::INFINITY;
    for _ in 0..5 {
        let mut pool = GraphemePool::new();
        let start = Instant::now();
        for grapheme in &corpus {
            std::hint::black_box(pool.intern(grapheme));
        }
        let elapsed = start.elapsed().as_nanos() as f64 / count as f64;
        best = best.min(elapsed);
        // Every entry must have taken its own slot. A corpus with repeats
        // would dedup through the index and never reach alloc(), and this
        // whole measurement would be of a hash lookup.
        assert_eq!(
            pool.total_slots(),
            count,
            "the corpus repeats graphemes, so it does not measure allocation"
        );
    }
    best
}

/// Distinct multi-codepoint graphemes, so every one takes a new slot rather
/// than deduplicating to the first. Interning the same grapheme 8000 times
/// would measure the index lookup and never reach the allocator.
pub fn intern_corpus(count: usize) -> Vec<String> {
    // A base letter with two combining marks: multi-codepoint, so it goes
    // through the pool rather than being stored inline in a cell, and still a
    // single grapheme cluster, which a trailing digit would not be.
    //
    // The three indices are a base-26/112/112 decomposition of `i` over the
    // ASCII letters and the combining diacritics at U+0300..U+036F, so every
    // entry is distinct for counts up to 326,144.
    const MARKS: u32 = 0x70;
    assert!(
        count <= 26 * (MARKS as usize) * (MARKS as usize),
        "corpus of {count} would repeat graphemes and stop reaching the allocator"
    );
    (0..count)
        .map(|i| {
            let base = char::from(b'a' + (i % 26) as u8);
            let first = mark(((i / 26) as u32) % MARKS);
            let second = mark(((i / (26 * MARKS as usize)) as u32) % MARKS);
            format!("{base}{first}{second}")
        })
        .collect()
}

/// The `index`-th combining diacritic, U+0300 upward.
const fn mark(index: u32) -> char {
    char::from_u32(0x0300 + index).expect("U+0300..U+036F are all valid scalar values")
}

pub fn checkerboard_layer(width: u16, height: u16) -> CellLayer {
    let mut layer = CellLayer::new(width, height);
    let style = Style::fg(Rgba::WHITE);
    for y in 0..height {
        for x in 0..width {
            let ch = if (x + y) % 2 == 0 { '·' } else { ' ' };
            layer.set_cell(x, y, Cell::new(ch, style));
        }
    }
    layer
}

/// A checkerboard base under a diorama layer and one overlay, the shape a
/// frame with a modal or a heads-up layer has. Both extra layers are sparse,
/// as real ones are: a full-coverage overlay would measure blending alone
/// rather than the composite path.
pub fn layered_reference_stack(width: u16, height: u16) -> SurfaceStack {
    let mut diorama = CellLayer::new(width, height);
    for y in 0..height {
        for x in 0..width {
            if (x + y) % 5 == 0 {
                diorama.set_cell(x, y, Cell::new('#', Style::fg(Rgba::GREEN.with_alpha(0.6))));
            }
        }
    }

    let mut overlay = CellLayer::new(width, height).with_opacity(0.6);
    for y in 0..height {
        for x in 0..width {
            if (x + y) % 7 == 0 {
                overlay.set_cell(x, y, Cell::new('*', Style::fg(Rgba::BLUE.with_alpha(0.5))));
            }
        }
    }

    let mut stack = SurfaceStack::new(checkerboard_layer(width, height));
    stack.set_diorama_layer(diorama);
    stack.push_overlay_layer(overlay);
    stack
}
