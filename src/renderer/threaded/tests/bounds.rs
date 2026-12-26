//! Dimension-boundary tests.

use super::super::{ThreadedRenderer, bound_dims};
use super::support::test_threaded_renderer;
use crate::buffer::OptimizedBuffer;

/// Assert that the renderer's dimensions describe an allocation it can
/// actually afford, and that they match the buffer behind them.
fn assert_bounded_dims(renderer: &mut ThreadedRenderer, input: (u32, u32)) {
    let (w, h) = input;
    let (cw, ch) = renderer.size();
    assert!(cw >= 1 && ch >= 1, "dims bounded to >= 1 for {w}x{h}");
    let cells = (cw as usize).saturating_mul(ch as usize);
    assert!(
        cells <= OptimizedBuffer::MAX_CELLS,
        "reported {cw}x{ch} exceeds MAX_CELLS for input {w}x{h}"
    );
    // The render thread reserves 20 bytes of ANSI scratch per cell from
    // these dimensions; unbounded, 100000x100000 asked for ~200 GB.
    assert!(
        cells.saturating_mul(20) <= 1 << 30,
        "scratch reservation for {cw}x{ch} exceeds 1 GiB for input {w}x{h}"
    );
    assert_eq!(
        renderer.buffer().size(),
        (cw, ch),
        "size() must describe the back buffer for input {w}x{h}"
    );
}

/// A garbage terminal size must not size the renderer's allocations.
///
/// `ThreadedRenderer` derives three allocations from the caller's
/// dimensions — the cell buffers, the render thread's ANSI scratch buffer
/// (20 bytes per cell) and the cached diff. Only the cell buffers clamped
/// themselves, so a 100000x100000 size query reserved ~200 GB of scratch:
/// lazy on macOS, a `handle_alloc_error` abort under a container memory
/// limit or strict overcommit. Bounding the dimensions at the boundary
/// also keeps `size()` equal to the buffer it describes.
#[test]
fn test_threaded_renderer_pathological_dimensions_do_not_over_allocate() {
    // Pairs whose clamped product stays small, so the test itself is
    // cheap. The both-edges-huge case clamps to ~1 GiB per cell buffer by
    // design, so it is checked through `bound_dims` below rather than by
    // building a multi-gigabyte renderer.
    let cases = [(u32::MAX / 2, 2), (2, u32::MAX / 2), (u32::MAX, 1), (0, 0)];

    for input in cases {
        let mut renderer = test_threaded_renderer(input.0, input.1);
        assert_bounded_dims(&mut renderer, input);
    }

    let mut renderer = test_threaded_renderer(80, 24);
    for input in cases {
        renderer
            .resize(input.0, input.1)
            .expect("resize must reach the render thread");
        assert_bounded_dims(&mut renderer, input);
    }
    renderer
        .resize(100, 50)
        .expect("resize must reach the render thread");
    assert_eq!(renderer.size(), (100, 50), "realistic sizes stay untouched");

    // The measured regression case: both edges beyond terminal addressing.
    let (cw, ch) = bound_dims(100_000, 100_000);
    assert!(
        u16::try_from(cw).is_ok() && u16::try_from(ch).is_ok(),
        "both edges must clamp to the terminal-addressable range"
    );
    assert!(
        (cw as usize).saturating_mul(ch as usize).saturating_mul(20) <= 1 << 30,
        "scratch reservation for 100000x100000 exceeds 1 GiB"
    );
}
