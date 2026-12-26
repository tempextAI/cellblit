//! Behavioral tests for `Theme::fingerprint` and `MarkdownStyle::fingerprint`
//!.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use cellblit::highlight::{Theme, TokenKind};
#[cfg(feature = "markdown")]
use cellblit::markdown::MarkdownStyle;
use cellblit::{Rgba, Style, TextAttributes};

struct CountingAlloc;

thread_local! {
    static TRACK_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static THREAD_ALLOCS: Cell<usize> = const { Cell::new(0) };
}

fn record_alloc() {
    let _ = TRACK_ALLOCS.try_with(|tracking| {
        if tracking.get() {
            let _ = THREAD_ALLOCS.try_with(|count| count.set(count.get() + 1));
        }
    });
}

#[allow(unsafe_code)]
// SAFETY: Every method delegates directly to `std::alloc::System` with the
// unchanged layout/pointer arguments and only increments a const thread-local counter.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc();
        // SAFETY: Delegating to `System::alloc` with caller's valid `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Delegating to `System::dealloc` with caller's pointer/layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc();
        // SAFETY: Delegating to `System::alloc_zeroed` with caller's `layout`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_alloc();
        // SAFETY: Delegating to `System::realloc` with caller's valid arguments.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn measure_allocs<T>(f: impl FnOnce() -> T) -> (T, usize) {
    THREAD_ALLOCS.with(|count| count.set(0));
    TRACK_ALLOCS.with(|tracking| tracking.set(true));
    let value = f();
    TRACK_ALLOCS.with(|tracking| tracking.set(false));
    let count = THREAD_ALLOCS.with(Cell::get);
    (value, count)
}

#[test]
fn fingerprint_is_zero_allocation_with_negative_control() {
    // Negative control: verify the counting allocator detects a real heap allocation.
    let (_, probe_allocs) = measure_allocs(|| {
        let buf = black_box(Vec::<u8>::with_capacity(64));
        buf.len()
    });
    assert!(
        probe_allocs >= 1,
        "negative control must observe at least one allocation"
    );

    let theme = Theme::dark().with_language_style(
        "Diff",
        TokenKind::Function,
        Style::fg(Rgba::from_rgb_u8(80, 250, 123)),
    );
    let (fp1, theme_allocs) = measure_allocs(|| black_box(theme.fingerprint()));
    let (fp2, theme_allocs_2) = measure_allocs(|| black_box(theme.fingerprint()));
    assert_eq!(theme_allocs, 0, "Theme::fingerprint must not allocate");
    assert_eq!(theme_allocs_2, 0, "Theme::fingerprint must not allocate");
    assert_eq!(fp1, fp2, "Theme::fingerprint must be deterministic");

    #[cfg(feature = "markdown")]
    {
        let style = MarkdownStyle {
            code_theme: theme,
            ..MarkdownStyle::default()
        };
        let (mfp1, md_allocs) = measure_allocs(|| black_box(style.fingerprint()));
        let (mfp2, md_allocs_2) = measure_allocs(|| black_box(style.fingerprint()));
        assert_eq!(md_allocs, 0, "MarkdownStyle::fingerprint must not allocate");
        assert_eq!(
            md_allocs_2, 0,
            "MarkdownStyle::fingerprint must not allocate"
        );
        assert_eq!(
            mfp1, mfp2,
            "MarkdownStyle::fingerprint must be deterministic"
        );
    }
}

#[test]
fn theme_fingerprint_changes_on_every_rendering_field() {
    let base_theme = Theme::dark();
    let base = base_theme.fingerprint();

    // Negative controls: identical instance and name-only difference keep the same fingerprint.
    assert_eq!(Theme::dark().fingerprint(), base);
    assert_eq!(
        Theme::new("alpha").fingerprint(),
        Theme::new("beta").fingerprint(),
        "non-rendering theme name must not change the rendering fingerprint"
    );

    // Every direct chrome / default-style rendering field.
    let accent = Rgba::from_rgb_u8(12, 34, 56);
    let variants = [
        (
            "default_style_fg",
            base_theme.clone().with_default_style(Style::fg(accent)),
        ),
        (
            "default_style_bg",
            base_theme.clone().with_default_style(Style::bg(accent)),
        ),
        (
            "default_style_attr",
            base_theme
                .clone()
                .with_default_style(Style::default().with_bold()),
        ),
        (
            "default_style_link_id",
            base_theme.clone().with_default_style(Style {
                fg: None,
                bg: None,
                attributes: TextAttributes::empty().with_link_id(7),
            }),
        ),
        ("background", base_theme.clone().with_background(accent)),
        ("foreground", base_theme.clone().with_foreground(accent)),
        ("selection", base_theme.clone().with_selection(accent)),
        ("cursor", base_theme.clone().with_cursor(accent)),
        ("line_number", base_theme.clone().with_line_number(accent)),
        (
            "line_number_active",
            base_theme.clone().with_line_number_active(accent),
        ),
        ("gutter", base_theme.clone().with_gutter(accent)),
        (
            "token_style",
            base_theme
                .clone()
                .with_style(TokenKind::Keyword, Style::fg(accent)),
        ),
        (
            "language_style",
            base_theme
                .clone()
                .with_language_style("diff", TokenKind::Function, Style::fg(accent)),
        ),
    ];

    for (label, variant) in variants {
        assert_ne!(
            variant.fingerprint(),
            base,
            "Theme::fingerprint must change when `{label}` changes"
        );
    }

    // Language styles compare ASCII case-insensitively and distinguish different languages.
    let diff_lower =
        base_theme
            .clone()
            .with_language_style("diff", TokenKind::Function, Style::fg(accent));
    let diff_upper =
        base_theme
            .clone()
            .with_language_style("DIFF", TokenKind::Function, Style::fg(accent));
    let rust_lang =
        base_theme
            .clone()
            .with_language_style("rust", TokenKind::Function, Style::fg(accent));
    assert_eq!(diff_lower.fingerprint(), diff_upper.fingerprint());
    assert_ne!(diff_lower.fingerprint(), rust_lang.fingerprint());

    // Rgba is hashed by f32 bits (sub-u8 float deltas differ; -0.0 and +0.0 match).
    let eps_a = base_theme
        .clone()
        .with_background(Rgba::new(0.5, 0.5, 0.5, 1.0));
    let eps_b = base_theme
        .clone()
        .with_background(Rgba::new(0.500_001, 0.5, 0.5, 1.0));
    assert_ne!(eps_a.fingerprint(), eps_b.fingerprint());

    let neg_zero = base_theme
        .clone()
        .with_background(Rgba::new(-0.0, 0.0, 0.0, 1.0));
    let pos_zero = base_theme.with_background(Rgba::new(0.0, 0.0, 0.0, 1.0));
    assert_eq!(neg_zero.fingerprint(), pos_zero.fingerprint());
}

#[cfg(feature = "markdown")]
#[test]
fn markdown_style_fingerprint_changes_on_every_field() {
    type StyleMutator = fn(&mut MarkdownStyle, Style, Rgba);

    let base_style = MarkdownStyle::default();
    let base = base_style.fingerprint();

    // Negative control: an unchanged instance keeps the same fingerprint.
    assert_eq!(MarkdownStyle::default().fingerprint(), base);

    let alt_style = Style::fg(Rgba::from_rgb_u8(9, 88, 177)).with_underline();
    let alt_color = Rgba::from_rgb_u8(44, 55, 66);

    let mutations: [(&str, StyleMutator); 18] = [
        ("h1", |s, st, _| s.h1 = st),
        ("h2", |s, st, _| s.h2 = st),
        ("h3", |s, st, _| s.h3 = st),
        ("body", |s, st, _| s.body = st),
        ("bold", |s, st, _| s.bold = st),
        ("italic", |s, st, _| s.italic = st),
        ("code", |s, st, _| s.code = st),
        ("code_block", |s, st, _| s.code_block = st),
        ("code_theme_light", |s, _, _| s.code_theme = Theme::light()),
        ("code_theme_nested_token", |s, st, _| {
            s.code_theme.set_style(TokenKind::String, st);
        }),
        ("blockquote", |s, st, _| s.blockquote = st),
        ("quote_bar", |s, st, _| s.quote_bar = st),
        ("link", |s, st, _| s.link = st),
        ("list_bullet", |s, st, _| s.list_bullet = st),
        ("rule_char", |s, _, _| s.rule_char = '='),
        ("rule_style", |s, st, _| s.rule_style = st),
        ("margin", |s, _, _| s.margin = s.margin.wrapping_add(1)),
        ("background", |s, _, c| s.background = c),
    ];

    for (label, mutate) in mutations {
        let mut candidate = base_style.clone();
        mutate(&mut candidate, alt_style, alt_color);
        assert_ne!(
            candidate.fingerprint(),
            base,
            "MarkdownStyle::fingerprint must change when `{label}` changes"
        );
    }
}
