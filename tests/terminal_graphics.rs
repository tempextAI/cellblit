use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use cellblit::renderer::FrameSideband;
use cellblit::terminal::graphics::{
    CellPlacement, DEFAULT_MAX_SIXEL_BYTES, EncodeError, Encoder, EnvironmentHints, GraphicsFrame,
    ImageId, IndexedRaster, Protocol, RasterError, Transport, kitty_virtual, quantize,
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfixture";

#[test]
fn kitty_png_is_transmitted_before_cells_and_placed_after_cells()
-> Result<(), Box<dyn std::error::Error>> {
    let encoder = Encoder::new(Protocol::Kitty, Transport::Direct);
    let frame: FrameSideband =
        encoder.encode_png(ImageId::new(7)?, PNG, CellPlacement::new(2, 3, 5, 6)?)?;
    let encoded = STANDARD.encode(PNG);

    assert_eq!(
        frame.before_cells(),
        format!("\x1b_Gq=2,i=7,a=t,f=100,t=d,m=0;{encoded}\x1b\\").as_bytes()
    );
    assert_eq!(
        frame.after_cells(),
        b"\x1b[s\x1b[4;3H\x1b_Gq=2,a=p,i=7,c=5,r=6,C=1,z=-1073741824\x1b\\\x1b[u"
    );
    Ok(())
}

#[test]
fn kitty_large_png_is_chunked_at_protocol_boundary() -> Result<(), Box<dyn std::error::Error>> {
    let mut png = PNG.to_vec();
    png.resize(3_073, 0xA5);
    let frame = Encoder::new(Protocol::Kitty, Transport::Direct).encode_png(
        ImageId::new(9)?,
        &png,
        CellPlacement::new(0, 0, 1, 1)?,
    )?;

    assert_eq!(count_bytes(frame.before_cells(), b"\x1b_G"), 2);
    assert!(
        frame
            .before_cells()
            .windows(4)
            .any(|window| window == b"m=1;")
    );
    assert!(
        frame
            .before_cells()
            .windows(4)
            .any(|window| window == b"m=0;")
    );
    Ok(())
}

#[test]
fn kitty_exact_chunk_boundary_uses_one_final_chunk() -> Result<(), Box<dyn std::error::Error>> {
    let mut png = PNG.to_vec();
    png.resize(3_072, 0xA5);
    let frame = Encoder::new(Protocol::Kitty, Transport::Direct).encode_png(
        ImageId::new(9)?,
        &png,
        CellPlacement::new(0, 0, 1, 1)?,
    )?;

    assert_eq!(count_bytes(frame.before_cells(), b"\x1b_G"), 1);
    assert!(
        frame
            .before_cells()
            .windows(4)
            .any(|window| window == b"m=0;")
    );
    assert!(
        !frame
            .before_cells()
            .windows(4)
            .any(|window| window == b"m=1;")
    );
    Ok(())
}

#[test]
fn iterm2_png_uses_cell_dimensions_and_restores_cursor() -> Result<(), Box<dyn std::error::Error>> {
    let frame = Encoder::new(Protocol::Iterm2, Transport::Direct).encode_png(
        ImageId::new(3)?,
        PNG,
        CellPlacement::new(4, 1, 10, 8)?,
    )?;
    let encoded = STANDARD.encode(PNG);

    assert!(
        frame.before_cells().is_empty(),
        "expected empty, got {:?}",
        frame.before_cells()
    );
    assert_eq!(
        frame.after_cells(),
        format!(
            "\x1b[s\x1b[2;5H\x1b]1337;File=inline=1;size={};width=10;height=8;preserveAspectRatio=1;doNotMoveCursor=1:{encoded}\x07\x1b[u",
            PNG.len()
        )
        .as_bytes()
    );
    Ok(())
}

#[test]
fn tmux_passthrough_wraps_protocol_escapes() -> Result<(), Box<dyn std::error::Error>> {
    let frame = Encoder::new(Protocol::Kitty, Transport::TmuxPassthrough).encode_png(
        ImageId::new(11)?,
        PNG,
        CellPlacement::new(0, 0, 2, 2)?,
    )?;

    assert!(frame.before_cells().starts_with(b"\x1bPtmux;\x1b\x1b_G"));
    assert!(frame.before_cells().ends_with(b"\x1b\\"));
    assert!(
        frame
            .after_cells()
            .windows(b"\x1bPtmux;\x1b\x1b_G".len())
            .any(|window| window == b"\x1bPtmux;\x1b\x1b_G")
    );
    Ok(())
}

#[test]
fn tmux_passthrough_wraps_iterm2_and_kitty_delete() -> Result<(), Box<dyn std::error::Error>> {
    let placement = CellPlacement::new(0, 0, 2, 2)?;
    let iterm2 = Encoder::new(Protocol::Iterm2, Transport::TmuxPassthrough).encode_png(
        ImageId::new(11)?,
        PNG,
        placement,
    )?;
    assert!(
        iterm2
            .after_cells()
            .windows(b"\x1bPtmux;\x1b\x1b]1337;File=".len())
            .any(|window| window == b"\x1bPtmux;\x1b\x1b]1337;File=")
    );

    let deleted =
        Encoder::new(Protocol::Kitty, Transport::TmuxPassthrough).delete(ImageId::new(11)?)?;
    assert!(
        deleted
            .before_cells()
            .starts_with(b"\x1bPtmux;\x1b\x1b_Gq=2,a=d")
    );
    Ok(())
}

#[test]
fn kitty_delete_frees_one_image_allocation() -> Result<(), Box<dyn std::error::Error>> {
    let frame = Encoder::new(Protocol::Kitty, Transport::Direct).delete(ImageId::new(42)?)?;

    assert_eq!(frame.before_cells(), b"\x1b_Gq=2,a=d,d=I,i=42\x1b\\");
    assert!(
        frame.after_cells().is_empty(),
        "expected empty, got {:?}",
        frame.after_cells()
    );
    Ok(())
}

#[test]
fn unsupported_operations_fail_explicitly() -> Result<(), Box<dyn std::error::Error>> {
    let placement = CellPlacement::new(0, 0, 1, 1)?;
    let id = ImageId::new(1)?;

    // Sixel encoder regression coverage
    // (encode_indexed, for indexed rasters), so feeding it PNG bytes is an
    // unsupported operation, not an absent protocol.
    assert!(matches!(
        Encoder::new(Protocol::Sixel, Transport::Direct).encode_png(id, PNG, placement),
        Err(EncodeError::UnsupportedOperation {
            protocol: Protocol::Sixel,
            ..
        })
    ));
    assert!(matches!(
        Encoder::new(Protocol::Iterm2, Transport::Direct).delete(id),
        Err(EncodeError::UnsupportedOperation {
            protocol: Protocol::Iterm2,
            ..
        })
    ));
    Ok(())
}

#[test]
fn malformed_and_oversized_pngs_fail_before_encoding() -> Result<(), Box<dyn std::error::Error>> {
    let placement = CellPlacement::new(0, 0, 1, 1)?;
    let id = ImageId::new(1)?;
    let encoder = Encoder::with_max_png_bytes(Protocol::Kitty, Transport::Direct, PNG.len());

    assert!(matches!(
        encoder.encode_png(id, b"not a png", placement),
        Err(EncodeError::InvalidPng)
    ));
    let mut oversized = PNG.to_vec();
    oversized.push(0);
    assert!(matches!(
        encoder.encode_png(id, &oversized, placement),
        Err(EncodeError::PngTooLarge { .. })
    ));
    Ok(())
}

#[test]
fn identifiers_and_placements_reject_zero_values() {
    assert!(ImageId::new(0).is_err());
    assert!(CellPlacement::new(0, 0, 0, 1).is_err());
    assert!(CellPlacement::new(0, 0, 1, 0).is_err());
    assert!(CellPlacement::new(u16::MAX, u16::MAX, 1, 1).is_ok());
}

#[test]
fn environment_hints_apply_protocol_precedence() {
    assert_eq!(EnvironmentHints::default().infer_protocol(), None);
    assert_eq!(
        EnvironmentHints {
            term: Some("xterm-kitty"),
            term_program: Some("WezTerm"),
            lc_terminal: None,
            kitty_window_id: Some("stale"),
        }
        .infer_protocol(),
        Some(Protocol::Iterm2)
    );
    assert_eq!(
        EnvironmentHints {
            term: Some("xterm-256color"),
            term_program: Some("Ghostty"),
            lc_terminal: None,
            kitty_window_id: None,
        }
        .infer_protocol(),
        Some(Protocol::Kitty)
    );
    assert_eq!(
        EnvironmentHints {
            term: Some("xterm-sixel"),
            term_program: None,
            lc_terminal: None,
            kitty_window_id: None,
        }
        .infer_protocol(),
        Some(Protocol::Sixel)
    );
}

#[test]
fn kitty_unicode_placeholder_cells_pass_through_unwrapped() -> Result<(), Box<dyn std::error::Error>>
{
    // U+10EEEE is the kitty graphics protocol Unicode placeholder codepoint.
    // Upstream anomalyco/opentui #1300 / PR #1301: wrapping placeholder cells
    // in OSC 66 text sizing makes kitty >= 0.40 draw blank cells where an
    // image belongs. This crate emits no OSC 66 or other width-annotation
    // sequence; this test locks bare byte pass-through on both grapheme
    // emission paths the diff renderer uses, so a future width-annotation
    // feature cannot wrap placeholders without failing here.
    use cellblit::ansi::AnsiWriter;
    use cellblit::buffer::OptimizedBuffer;
    use cellblit::{GraphemePool, Style};

    const PLACEHOLDER_UTF8: &[u8] = "\u{10EEEE}".as_bytes();
    // First cell carries a row diacritic (multi-codepoint grapheme, pooled);
    // the remaining three are bare placeholders, mirroring the upstream repro.
    let row = concat!(
        "\u{10EEEE}\u{0305}",
        "\u{10EEEE}",
        "\u{10EEEE}",
        "\u{10EEEE}"
    );

    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(8, 1);
    buffer.draw_text_with_pool(&mut pool, 0, 0, row, Style::default());
    for x in 0..4 {
        let cell = buffer.get(x, 0).ok_or("cell in range")?;
        assert_eq!(
            cell.display_width(),
            1,
            "placeholder cell {x} must occupy exactly one cell"
        );
    }

    // Both pooled cell-emission paths used by the renderer diff emit.
    let emit = |use_pool_and_link: bool, pool: &GraphemePool, buffer: &OptimizedBuffer| {
        let mut writer = AnsiWriter::new(Vec::new());
        for x in 0..4 {
            let cell = buffer.get(x, 0).expect("cell in range");
            if use_pool_and_link {
                writer.write_cell_with_pool_and_link(cell, pool, None);
            } else {
                writer.write_cell_with_link_and_pool(cell, None, pool);
            }
        }
        writer.buffer().to_vec()
    };

    for path in [false, true] {
        let emitted = emit(path, &pool, &buffer);
        assert_eq!(
            count_bytes(&emitted, PLACEHOLDER_UTF8),
            4,
            "all four placeholder cells must emit bare U+10EEEE bytes"
        );
        assert_eq!(
            count_bytes(&emitted, "\u{10EEEE}\u{0305}".as_bytes()),
            1,
            "the diacritic-carrying placeholder grapheme must stay contiguous"
        );
        assert_eq!(
            count_bytes(&emitted, b"\x1b]66"),
            0,
            "placeholder cells must never be wrapped in OSC 66 text sizing"
        );
    }
    Ok(())
}

#[test]
fn sixel_indexed_raster_round_trips_through_the_wrapper() -> Result<(), Box<dyn std::error::Error>>
{
    let raster = IndexedRaster::new(1, 1, vec![[255, 0, 0, 255]], vec![0])?;
    let frame = Encoder::new(Protocol::Sixel, Transport::Direct)
        .encode_indexed(&raster, CellPlacement::new(0, 0, 1, 1)?)?;

    assert!(
        frame.before_cells().is_empty(),
        "expected empty, got {:?}",
        frame.before_cells()
    );
    // "\x1bP0;1;0q" is the DCS sixel introducer (P2=1 leaves uncovered pixels
    // transparent); it follows the cursor save and CUP that address the frame.
    assert!(
        frame
            .after_cells()
            .windows(b"\x1bP0;1;0q".len())
            .any(|window| window == b"\x1bP0;1;0q"),
        "SIXEL frame must carry the DCS introducer"
    );
    Ok(())
}

#[test]
fn kitty_virtual_placement_registers_without_addressing_the_cursor()
-> Result<(), Box<dyn std::error::Error>> {
    let encoder = Encoder::new(Protocol::Kitty, Transport::Direct);
    let frame =
        encoder.encode_kitty_virtual_png(ImageId::new(6)?, PNG, CellPlacement::new(0, 0, 2, 2)?)?;

    assert!(
        frame.after_cells().is_empty(),
        "expected empty, got {:?}",
        frame.after_cells()
    );
    assert!(
        frame
            .before_cells()
            .windows(b"a=p,U=1".len())
            .any(|window| window == b"a=p,U=1"),
        "virtual placement registration must set a=p and U=1"
    );

    // DIACRITICS addresses 297 rows and 297 columns; 298 is one past the edge.
    let oversized = CellPlacement::new(0, 0, 298, 1)?;
    assert!(matches!(
        encoder.encode_kitty_virtual_png(ImageId::new(6)?, PNG, oversized),
        Err(EncodeError::VirtualPlacementTooLarge {
            width: 298,
            height: 1,
            ..
        })
    ));
    Ok(())
}

#[test]
fn re_exports_are_reachable() -> Result<(), Box<dyn std::error::Error>> {
    let _ = DEFAULT_MAX_SIXEL_BYTES;
    let _ = quantize::MAX_DISTANCE_EVALUATIONS;

    let frame = GraphicsFrame::default();
    assert!(frame.is_empty());
    let sideband: FrameSideband = frame.into();
    assert!(sideband.is_empty());

    match IndexedRaster::new(0, 1, vec![[0, 0, 0, 255]], vec![]) {
        Err(RasterError::ZeroWidth) => {}
        other => return Err(format!("expected RasterError::ZeroWidth, got {other:?}").into()),
    }

    let cell = kitty_virtual::placeholder_cell(ImageId::new(1)?, 0, 0)?;
    assert!(cell.text().starts_with('\u{10EEEE}'));
    Ok(())
}

fn count_bytes(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}
