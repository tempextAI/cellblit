use super::*;
use crate::retained::image::options::{ImageProtocol, ImageRenderableOptions};

#[test]
fn kitty_budget_encoders_reject_unfillable_tiny_budget() -> Result<(), Box<dyn std::error::Error>> {
    let rgba = vec![0xAB_u8; 8 * 8 * 4];
    let native = NativeImage::from_rgba(rgba, 8, 8)?;
    let mut img = ImageRenderable::new(ImageRenderableOptions {
        protocol: ImageProtocol::Kitty,
        max_png_bytes: 8,
        ..ImageRenderableOptions::default()
    });
    img.set_max_kitty_frame_bytes(8);

    let direct_err = img.encode_kitty_direct_for_frame(
        &native,
        (native.width(), native.height()),
        None,
        KittyCompression::None,
        None,
    );
    assert!(
        matches!(direct_err, Err(ImageRenderableError::Encode(_))),
        "expected Encode error from direct frame helper, got {direct_err:?}"
    );

    let placement = CellPlacement::new(0, 0, 4, 2)?;
    let virtual_err = img.encode_kitty_virtual_for_frame(
        &native,
        placement,
        (native.width(), native.height()),
        None,
        KittyCompression::None,
        None,
    );
    assert!(
        matches!(virtual_err, Err(ImageRenderableError::Encode(_))),
        "expected Encode error from virtual frame helper, got {virtual_err:?}"
    );

    let retry_fallback = img.try_placement_size_retry(
        &native,
        (native.width(), native.height()),
        img.max_kitty_frame_bytes,
        Some(8),
        KittyCompression::None,
        |encoder, bytes| encoder.encode_kitty_transmit_png(img.image_id, bytes),
    )?;
    assert!(
        matches!(retry_fallback, Some(KittyEncodeOutcome::FallbackBlocks)),
        "expected FallbackBlocks when placement retry exceeds frame_limit"
    );
    let retry_none = img.try_placement_size_retry(
        &native,
        (native.width(), native.height()),
        img.max_kitty_frame_bytes,
        None,
        KittyCompression::None,
        |encoder, bytes| encoder.encode_kitty_transmit_png(img.image_id, bytes),
    )?;
    assert!(retry_none.is_none());

    let png = encode_rgba_png(native.width(), native.height(), native.rgba())?;
    let scaled_err = img.encode_scaled_kitty_png(
        &native,
        &png,
        img.max_kitty_frame_bytes,
        KittyCompression::None,
        |encoder, bytes| encoder.encode_kitty_transmit_png(img.image_id, bytes),
    );
    assert!(
        matches!(scaled_err, Err(ImageRenderableError::Encode(_))),
        "expected Encode error from scaled helper, got {scaled_err:?}"
    );

    // Positive control: raising budgets allows all helpers to succeed.
    img.max_png_bytes = 64 * 1024;
    img.set_max_kitty_frame_bytes(64 * 1024);
    assert!(matches!(
        img.encode_kitty_direct_for_frame(
            &native,
            (native.width(), native.height()),
            None,
            KittyCompression::None,
            None,
        ),
        Ok(KittyEncodeOutcome::Encoded(..))
    ));
    assert!(matches!(
        img.encode_kitty_virtual_for_frame(
            &native,
            placement,
            (native.width(), native.height()),
            None,
            KittyCompression::None,
            None,
        ),
        Ok(KittyEncodeOutcome::Encoded(..))
    ));
    assert!(matches!(
        img.try_placement_size_retry(
            &native,
            (native.width(), native.height()),
            img.max_kitty_frame_bytes,
            Some(64 * 1024),
            KittyCompression::None,
            |encoder, bytes| encoder.encode_kitty_transmit_png(img.image_id, bytes),
        )?,
        Some(KittyEncodeOutcome::Encoded(..))
    ));
    assert!(
        img.encode_scaled_kitty_png(
            &native,
            &png,
            img.max_kitty_frame_bytes,
            KittyCompression::None,
            |encoder, bytes| encoder.encode_kitty_transmit_png(img.image_id, bytes),
        )
        .is_ok()
    );
    Ok(())
}

#[test]
fn sixel_send_on_change_caches_full_repaint_and_invalidates_on_key_changes()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::retained::base::{Renderable, RenderableOptions};
    use crate::terminal::Capabilities;

    let black = NativeImage::from_rgba([0, 0, 0, 255].repeat(8 * 4), 8, 4)?;
    let white = NativeImage::from_rgba([255, 255, 255, 255].repeat(8 * 4), 8, 4)?;
    let mut img = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left: 2,
            top: 3,
            width: Some(4),
            height: Some(2),
            ..RenderableOptions::default()
        },
        source: Some(black.into()),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Sixel,
        has_pixel_resolution: true,
        ..ImageRenderableOptions::default()
    });
    let caps = Capabilities {
        sixel: true,
        sixel_color_registers: Some(64),
        ..Capabilities::default()
    };
    let expected_rect = Rect::new(2, 3, 4, 2);

    // Frame 1: fresh Sixel payload goes to after_cells and reserves the region.
    let mut first = FrameSideband::default();
    img.emit_sideband(
        SidebandPass::new(1, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 10))),
        &mut first,
    );
    assert!(
        !first.after_cells().is_empty(),
        "first Sixel frame must emit payload in after_cells"
    );
    assert_eq!(first.on_full_repaint(), b"");
    assert_eq!(first.reserved_regions(), [expected_rect]);
    assert_eq!(img.cache_stats().sixel_misses, 1);
    assert_eq!(img.cache_stats().sixel_hits, 0);

    // Frame 2: unchanged key (even with a different render_size and resume_count)
    // emits nothing in after_cells and carries cached bytes in on_full_repaint.
    let mut pass2 = SidebandPass::new(2, &caps)
        .with_cell_pixel_size(Some((2, 2)))
        .with_render_size(Some((30, 12)));
    pass2.resume_count = 3;
    let mut second = FrameSideband::default();
    img.emit_sideband(pass2, &mut second);
    assert_eq!(second.before_cells(), b"");
    assert_eq!(second.after_cells(), b"");
    assert_eq!(second.on_full_repaint(), first.after_cells());
    assert_eq!(second.reserved_regions(), [expected_rect]);
    assert_eq!(img.cache_stats().sixel_hits, 1);

    // Negative control 1: changing cell_pixel_size invalidates the cache and re-sends.
    let mut third = FrameSideband::default();
    img.emit_sideband(
        SidebandPass::new(3, &caps).with_cell_pixel_size(Some((4, 4))),
        &mut third,
    );
    assert!(
        !third.after_cells().is_empty(),
        "changed cell pixel size must re-emit in after_cells"
    );
    assert_eq!(third.on_full_repaint(), b"");
    assert_eq!(third.reserved_regions(), [expected_rect]);
    assert_eq!(img.cache_stats().sixel_misses, 2);

    // Negative control 2: replacing the source invalidates the cache and re-sends.
    img.set_source(Some(white.into()));
    let mut fourth = FrameSideband::default();
    img.emit_sideband(
        SidebandPass::new(4, &caps).with_cell_pixel_size(Some((4, 4))),
        &mut fourth,
    );
    assert!(
        !fourth.after_cells().is_empty(),
        "new source must re-emit in after_cells"
    );
    assert_ne!(fourth.after_cells(), third.after_cells());
    assert_eq!(fourth.on_full_repaint(), b"");
    assert_eq!(img.cache_stats().sixel_misses, 3);

    // Negative control 3: hiding erases the rect and clears cached state so
    // showing again sends in after_cells rather than on_full_repaint.
    img.set_visible(false);
    let mut hidden = FrameSideband::default();
    img.emit_sideband(
        SidebandPass::new(5, &caps).with_cell_pixel_size(Some((4, 4))),
        &mut hidden,
    );
    assert!(
        !hidden.before_cells().is_empty(),
        "hiding must erase the previously drawn Sixel cells"
    );
    assert_eq!(hidden.after_cells(), b"");
    assert_eq!(hidden.on_full_repaint(), b"");
    assert_eq!(hidden.reserved_regions(), [] as [Rect; 0]);

    img.set_visible(true);
    let mut shown_again = FrameSideband::default();
    img.emit_sideband(
        SidebandPass::new(6, &caps).with_cell_pixel_size(Some((4, 4))),
        &mut shown_again,
    );
    assert_eq!(shown_again.before_cells(), b"");
    assert_eq!(shown_again.after_cells(), fourth.after_cells());
    assert_eq!(shown_again.on_full_repaint(), b"");
    assert_eq!(shown_again.reserved_regions(), [expected_rect]);
    Ok(())
}
