use super::contracts::{
    ContentView, POOL_REUSE_COMPLETE, POOL_REUSE_MARKER, assert_commit, box_node, buffer_views,
    document, positioned_text_document, render_host_views, run_isolated_test_with_marker,
    test_error, text_node,
};
use cellblit::buffer::ClipRect;
use cellblit::framework::{
    TerminalHost, TerminalHostError, WidthProfile, WidthProfileError,
};
use cellblit::retained::{BoxBorderStyle, BoxWidgetOptions, RenderableOptions};
use cellblit::{
    Cell, CellContent, GraphemeId, GraphemePool, OptimizedBuffer, Rgba, Style, WidthMethod,
};
use std::collections::BTreeSet;
use std::error::Error;
use std::time::Duration;

#[test]
fn explicit_profile_replacement_and_invalid_profile_are_atomic() -> Result<(), Box<dyn Error>> {
    let base = WidthProfile::new(WidthMethod::WcWidth);
    let narrow = base.try_with_override('①', 1)?;
    let wide = base.try_with_override('①', 2)?;
    let candidate = |background| positioned_text_document("①X", background);
    let mut host = TerminalHost::new();
    let mut pool = GraphemePool::new();

    assert_commit(
        host.replace_document_with_profile(candidate(Rgba::RED), narrow.clone())?,
        1,
        1,
    );
    assert_eq!(host.width_profile(), &narrow);
    let narrow_frame = render_host_views(&host, 8, 3, &mut pool);
    let first_index = 2 + 8;
    assert_eq!(
        narrow_frame.get(first_index).map(|cell| cell.content),
        Some(ContentView::Grapheme {
            width: 1,
            global: true,
            placeholder: false,
        })
    );
    assert_eq!(
        narrow_frame.get(first_index + 1).map(|cell| cell.content),
        Some(ContentView::Character('X'))
    );

    assert_commit(
        host.replace_document_with_profile(candidate(Rgba::BLUE), wide.clone())?,
        2,
        1,
    );
    assert_eq!(host.width_profile(), &wide);
    let wide_frame = render_host_views(&host, 8, 3, &mut pool);
    assert_eq!(
        wide_frame.get(first_index).map(|cell| cell.content),
        Some(ContentView::Grapheme {
            width: 2,
            global: true,
            placeholder: false,
        })
    );
    assert_eq!(
        wide_frame.get(first_index + 1).map(|cell| cell.content),
        Some(ContentView::Continuation)
    );
    assert_eq!(
        wide_frame.get(first_index + 2).map(|cell| cell.content),
        Some(ContentView::Character('X'))
    );
    assert_ne!(narrow_frame, wide_frame);

    assert_eq!(
        base.try_with_override('①', 128),
        Err(WidthProfileError::WidthTooLarge {
            width: 128,
            max: 127,
        })
    );
    assert_eq!(host.revision(), 2);
    assert_eq!(host.width_profile(), &wide);

    let invalid_border_profile = wide.try_with_override('+', 2)?;
    let invalid_border_document = document(
        vec![box_node(
            "invalid-border",
            RenderableOptions {
                width: Some(4),
                height: Some(3),
                ..Default::default()
            },
            BoxWidgetOptions {
                border: true,
                border_style: BoxBorderStyle::Ascii,
                ..Default::default()
            },
            Vec::new(),
        )],
        Rgba::GREEN,
    );
    assert_eq!(
        host.replace_document_with_profile(invalid_border_document, invalid_border_profile),
        Err(TerminalHostError::InvalidBorderGlyphWidth {
            glyph: '+',
            width: 2,
        })
    );
    assert_eq!(host.revision(), 2);
    assert_eq!(host.width_profile(), &wide);
    assert_eq!(render_host_views(&host, 8, 3, &mut pool), wide_frame);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn caller_pool_ownership_transitions_are_exact() -> Result<(), Box<dyn Error>> {
    // The process-global pool has no public count or lookup API. The explicit
    // caller pool is therefore the only owner whose transitions consumers can
    // observe; the source-shape control below covers direct second-pool use.
    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(8, 2);
    assert_eq!(pool.active_count(), 0);

    buffer.draw_text_with_pool(&mut pool, 0, 0, "a\u{301}", Style::fg(Rgba::RED));
    assert_eq!(pool.active_count(), 1);
    let Some(CellContent::Grapheme(local_id)) = buffer.get(0, 0).map(|cell| cell.content) else {
        return Err(test_error("caller-local complex grapheme was not pooled").into());
    };
    assert!(!local_id.is_global());
    assert_eq!(pool.get(local_id), Some("a\u{301}"));

    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let mut host = TerminalHost::new();
    assert_commit(
        host.replace_document_with_profile(
            document(
                vec![text_node(
                    "long",
                    "b\u{301}LONG",
                    RenderableOptions::default(),
                )],
                Rgba::RED,
            ),
            profile.clone(),
        )?,
        1,
        1,
    );
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert_eq!(pool.active_count(), 0);
    let Some(CellContent::Grapheme(global_id)) = buffer.get(0, 0).map(|cell| cell.content) else {
        return Err(test_error("host complex grapheme was not frozen in the frame").into());
    };
    assert!(global_id.is_global());
    assert_eq!(global_id.width(), 1);
    assert_eq!(
        buffer.get(1, 0).map(|cell| cell.content),
        Some(CellContent::Char('L'))
    );

    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert_eq!(
        pool.active_count(),
        0,
        "repeated render leaked caller state"
    );

    assert_commit(
        host.replace_document_with_profile(
            document(
                vec![text_node("short", "S", RenderableOptions::default())],
                Rgba::BLUE,
            ),
            profile,
        )?,
        2,
        1,
    );
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(
        buffer.get(0, 0).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Char('S'), Rgba::BLUE))
    );
    for x in 1..=5 {
        assert_eq!(
            buffer.get(x, 0).map(|cell| (cell.content, cell.bg)),
            Some((CellContent::Empty, Rgba::BLUE)),
            "long-to-short replacement left stale cell {x}"
        );
    }

    assert_commit(host.clear()?, 3, 0);
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert_eq!(pool.active_count(), 0);
    assert!(
        buffer
            .cells()
            .iter()
            .all(|cell| cell.content == CellContent::Empty && cell.bg == Rgba::BLACK)
    );
    buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn profiled_later_fills_preserve_or_release_managed_references_publicly()
-> Result<(), Box<dyn Error>> {
    if std::env::var_os(POOL_REUSE_MARKER).is_none() {
        return run_isolated_test_with_marker(
            "profiles::profiled_later_fills_preserve_or_release_managed_references_publicly",
            POOL_REUSE_MARKER,
            "genesis-fwkc6-pool-reuse",
            POOL_REUSE_COMPLETE,
            Duration::from_secs(10),
        );
    }

    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let fill_document = |text_id: String, cluster: &str, fill: Rgba| {
        document(
            vec![
                text_node(text_id, cluster, RenderableOptions::default()),
                box_node(
                    "later-fill",
                    RenderableOptions {
                        width: Some(1),
                        height: Some(1),
                        z_index: 1,
                        ..Default::default()
                    },
                    BoxWidgetOptions {
                        background_color: Some(fill),
                        should_fill: true,
                        ..Default::default()
                    },
                    Vec::new(),
                ),
            ],
            Rgba::BLACK,
        )
    };
    let opaque_clusters = [
        "i\u{301}\u{302}",
        "j\u{301}\u{302}",
        "k\u{301}\u{302}",
        "l\u{301}\u{302}",
        "m\u{301}\u{302}",
        "n\u{301}\u{302}",
        "o\u{301}\u{302}",
        "p\u{301}\u{302}",
    ];
    let mut host = TerminalHost::new();
    let mut owner_pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(2, 1);
    let mut reused_slots = BTreeSet::new();
    for (index, cluster) in opaque_clusters.iter().enumerate() {
        host.replace_document_with_profile(
            fill_document(format!("opaque-{index}"), cluster, Rgba::RED),
            profile.clone(),
        )?;
        host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
        assert_eq!(
            buffer.get(0, 0).map(|cell| (cell.content, cell.bg)),
            Some((CellContent::Empty, Rgba::RED))
        );
        assert_eq!(owner_pool.active_count(), 0);

        let mut probe = OptimizedBuffer::new(2, 1);
        probe.draw_text(0, 0, cluster, Style::NONE);
        let Some(CellContent::Grapheme(probe_id)) = probe.get(0, 0).map(|cell| cell.content) else {
            return Err(test_error("global reuse probe was not pooled").into());
        };
        assert!(probe_id.is_global());
        reused_slots.insert(probe_id.pool_id());
        probe.clear_with_pool(&mut owner_pool, Rgba::BLACK);
    }
    assert!(
        reused_slots.len() <= 4,
        "same-frame orphan drain did not permit global slot reuse: {reused_slots:?}"
    );

    let retained = "r\u{301}\u{302}";
    host.replace_document_with_profile(
        fill_document(
            "translucent".to_owned(),
            retained,
            Rgba::new(0.0, 0.0, 1.0, 0.5),
        ),
        profile.clone(),
    )?;
    host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
    let Some(CellContent::Grapheme(retained_id)) = buffer.get(0, 0).map(|cell| cell.content) else {
        return Err(test_error("translucent fill displaced retained content").into());
    };
    assert!(retained_id.is_global());
    let retained_frame = buffer_views(&buffer);
    host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
    assert_eq!(buffer_views(&buffer), retained_frame);
    assert!(matches!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Grapheme(id)) if id.is_global()
    ));

    host.replace_document_with_profile(
        fill_document("opaque-final".to_owned(), retained, Rgba::GREEN),
        profile,
    )?;
    host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
    assert_eq!(
        buffer.get(0, 0).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, Rgba::GREEN))
    );
    assert_eq!(owner_pool.active_count(), 0);
    if let Some(marker) = std::env::var_os(POOL_REUSE_MARKER) {
        std::fs::write(marker, POOL_REUSE_COMPLETE)?;
    }
    Ok(())
}

#[test]
fn caller_pool_exhaustion_uses_public_unresolved_blank_and_clipping() -> Result<(), Box<dyn Error>>
{
    // Retained document drawing uses a private process-global pool whose limit
    // is not configurable through public API. This behavioral control therefore
    // forces the exported caller-pool failure and public unresolved-cell path;
    // the linked mechanical test below covers retained profile-scoped fallback.
    let family = "👨‍👩‍👧";
    let mut exhausted = GraphemePool::with_soft_limit(0);
    assert_eq!(exhausted.try_intern_with_width(family, 2), None);
    assert_eq!(exhausted.active_count(), 0);
    let unresolved = Cell::from_grapheme(family, Style::fg(Rgba::RED).with_bg(Rgba::GREEN));
    let CellContent::Grapheme(unresolved_id) = unresolved.content else {
        return Err(test_error("public unresolved grapheme path returned a plain cell").into());
    };
    assert!(unresolved_id.is_placeholder());
    assert_eq!(unresolved_id, GraphemeId::placeholder(2));
    assert_eq!(unresolved.display_width(), 2);
    let mut output = Vec::new();
    unresolved.write_content_with_pool(&mut output, |id| exhausted.get(id).map(str::to_owned))?;
    assert_eq!(output.as_slice(), b"  ");
    assert_eq!(exhausted.active_count(), 0);

    let mut source = OptimizedBuffer::new(2, 1);
    source.set_with_pool(&mut exhausted, 0, 0, unresolved);
    source.set_with_pool(&mut exhausted, 1, 0, Cell::continuation(Rgba::GREEN));
    assert_eq!(exhausted.active_count(), 0);
    assert_eq!(
        source
            .get(0, 0)
            .map(|cell| (cell.content, cell.fg, cell.bg, cell.display_width())),
        Some((
            CellContent::Grapheme(unresolved_id),
            Rgba::RED,
            Rgba::GREEN,
            2,
        ))
    );
    assert_eq!(
        source.get(1, 0).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Continuation, Rgba::GREEN))
    );

    let mut clipped = OptimizedBuffer::new(2, 1);
    clipped.clear(Rgba::BLACK);
    clipped.push_scissor(ClipRect::new(0, 0, 1, 1));
    clipped.draw_buffer_region_with_pool(&mut exhausted, 0, 0, &source, 0, 0, 2, 1, false);
    clipped.pop_scissor();
    assert_eq!(exhausted.active_count(), 0);
    assert_eq!(
        clipped
            .get(0, 0)
            .map(|cell| (cell.content, cell.fg, cell.bg)),
        Some((CellContent::Empty, Rgba::RED, Rgba::GREEN))
    );
    assert_eq!(
        clipped.get(1, 0).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, Rgba::BLACK)),
        "clipped continuation must not be written or interned"
    );
    source.clear_with_pool(&mut exhausted, Rgba::BLACK);
    clipped.clear_with_pool(&mut exhausted, Rgba::BLACK);
    assert_eq!(exhausted.active_count(), 0);
    Ok(())
}
