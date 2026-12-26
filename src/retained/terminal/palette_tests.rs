use std::cell::RefCell;
use std::error::Error;
use std::rc::Rc;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::base::Renderable;
use crate::retained::terminal::{TerminalDataSource, TerminalOptions, TerminalRenderable};
use crate::style::TextAttributes;

type TestResult = Result<(), Box<dyn Error>>;
type Replies = Rc<RefCell<Vec<u8>>>;

fn new_terminal() -> Result<(TerminalRenderable, Replies), Box<dyn Error>> {
    let replies = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&replies);
    let options = TerminalOptions {
        cols: Some(20),
        rows: Some(4),
        on_data: Some(Box::new(move |data, source| {
            if source == TerminalDataSource::Response
                && let Ok(mut buf) = sink.try_borrow_mut()
            {
                buf.extend_from_slice(data);
            }
        })),
        ..TerminalOptions::default()
    };
    Ok((TerminalRenderable::new("term", options)?, replies))
}

fn take_replies(replies: &Replies) -> Result<String, Box<dyn Error>> {
    let bytes = std::mem::take(
        &mut *replies
            .try_borrow_mut()
            .map_err(|_| "replies buffer already borrowed")?,
    );
    Ok(String::from_utf8(bytes)?)
}

/// P1: OSC 4 queries report defaults and updated colours, supporting both ST
/// and BEL terminators, multiple pairs per sequence, and X11 colour specs.
#[test]
fn osc_4_sets_and_reports_a_palette_entry() -> TestResult {
    let (mut terminal, replies) = new_terminal()?;

    assert_eq!(terminal.palette_color(1), Rgba::from_256_color(1));
    terminal.write("\x1b]4;1;?\x1b\\");
    assert_eq!(take_replies(&replies)?, "\x1b]4;1;rgb:8080/0000/0000\x1b\\");

    terminal.write("\x1b]4;1;rgb:11/22/33\x1b\\\x1b]4;1;?\x1b\\");
    assert_eq!(take_replies(&replies)?, "\x1b]4;1;rgb:1111/2222/3333\x1b\\");
    assert_eq!(
        terminal.palette_color(1),
        Rgba::from_rgb_u8(0x11, 0x22, 0x33)
    );
    // Negative control: neighbouring entries stay at their defaults.
    assert_eq!(terminal.palette_color(2), Rgba::from_256_color(2));
    assert_ne!(
        terminal.palette_color(2),
        Rgba::from_rgb_u8(0x11, 0x22, 0x33)
    );

    // Multi-pair sequence with 16-bit rgb:, #rrggbb, and BEL terminator.
    terminal.write("\x1b]4;2;rgb:aaaa/bbbb/cccc;200;#123456;2;?;200;?\x07");
    assert_eq!(
        take_replies(&replies)?,
        "\x1b]4;2;rgb:aaaa/bbbb/cccc\x07\x1b]4;200;rgb:1212/3434/5656\x07"
    );
    assert_eq!(
        terminal.palette_color(2),
        Rgba::from_rgb_u8(0xaa, 0xbb, 0xcc)
    );
    assert_eq!(
        terminal.palette_color(200),
        Rgba::from_rgb_u8(0x12, 0x34, 0x56)
    );

    Ok(())
}

/// P2: DECSTR (`CSI ! p`) and RIS (`ESC c`) restore the 256-colour palette
/// while preserving OSC 10, 11, and 12 dynamic colours and existing RIS resets.
#[test]
fn full_and_soft_reset_restore_palette_entry_1() -> TestResult {
    let (mut terminal, replies) = new_terminal()?;

    terminal.write(
        "\x1b]10;rgb:11/22/33\x1b\\\
         \x1b]11;rgb:44/55/66\x1b\\\
         \x1b]12;rgb:77/88/99\x1b\\\
         \x1b]4;1;rgb:aa/bb/cc\x1b\\\
         \x1b]4;2;rgb:10/20/30\x1b\\",
    );
    assert_eq!(
        terminal.palette_color(1),
        Rgba::from_rgb_u8(0xaa, 0xbb, 0xcc)
    );
    assert_eq!(
        terminal.palette_color(2),
        Rgba::from_rgb_u8(0x10, 0x20, 0x30)
    );

    // Negative control: CSI with a non-zero parameter before `! p` is not DECSTR.
    terminal.write("\x1b[1!p");
    assert_eq!(
        terminal.palette_color(1),
        Rgba::from_rgb_u8(0xaa, 0xbb, 0xcc)
    );

    // DECSTR resets the palette and keeps OSC 10-12 dynamic colours.
    terminal.write(
        "\x1b[!p\x1b]4;1;?\x1b\\\x1b]4;2;?\x1b\\\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]12;?\x1b\\",
    );
    assert_eq!(
        take_replies(&replies)?,
        "\x1b]4;1;rgb:8080/0000/0000\x1b\\\
         \x1b]4;2;rgb:0000/8080/0000\x1b\\\
         \x1b]10;rgb:1111/2222/3333\x1b\\\
         \x1b]11;rgb:4444/5555/6666\x1b\\\
         \x1b]12;rgb:7777/8888/9999\x1b\\"
    );
    assert_eq!(terminal.palette_color(1), Rgba::from_256_color(1));
    assert_eq!(terminal.palette_color(2), Rgba::from_256_color(2));
    assert_eq!(
        terminal.cursor_color(),
        Some(Rgba::from_rgb_u8(0x77, 0x88, 0x99))
    );

    // RIS resets the palette and reverse video while keeping OSC 10-12.
    terminal.write("\x1b]4;1;rgb:de/ad/be\x1b\\\x1b[?5h\x1bc\x1b]4;1;?\x1b\\\x1b]10;?\x1b\\x");
    assert_eq!(
        take_replies(&replies)?,
        "\x1b]4;1;rgb:8080/0000/0000\x1b\\\x1b]10;rgb:1111/2222/3333\x1b\\"
    );
    assert_eq!(terminal.palette_color(1), Rgba::from_256_color(1));

    let mut buffer = OptimizedBuffer::new(20, 4);
    terminal.render(&mut buffer, 0.0);
    let cell = buffer.get(0, 0).ok_or("missing cell at (0, 0)")?;
    assert!(!cell.attributes.contains(TextAttributes::INVERSE));

    Ok(())
}

/// P3: Palette changes and resets redraw already-written indexed-colour cells,
/// including wide-character continuation backgrounds.
#[test]
fn palette_set_and_resets_redraw_indexed_cells() -> TestResult {
    let (mut terminal, _replies) = new_terminal()?;
    let mut buffer = OptimizedBuffer::new(20, 4);

    // Foreground index 1, background index 200, ASCII cell + wide cell.
    terminal.write("\x1b[31;48;5;200mA中");
    terminal.render(&mut buffer, 0.0);

    let head = buffer.get(0, 0).ok_or("missing cell at (0, 0)")?;
    let wide_tail = buffer.get(2, 0).ok_or("missing cell at (2, 0)")?;
    assert_eq!(head.fg, Rgba::from_256_color(1));
    assert_eq!(head.bg, Rgba::from_256_color(200));
    assert_eq!(wide_tail.bg, Rgba::from_256_color(200));

    // Update palette entries 1 and 200 without rewriting the text.
    terminal.write("\x1b]4;1;rgb:12/34/56;200;rgb:65/43/21\x1b\\");
    terminal.render(&mut buffer, 0.0);
    let head = buffer.get(0, 0).ok_or("missing cell at (0, 0)")?;
    let wide_tail = buffer.get(2, 0).ok_or("missing cell at (2, 0)")?;
    assert_eq!(head.fg, Rgba::from_rgb_u8(0x12, 0x34, 0x56));
    assert_eq!(head.bg, Rgba::from_rgb_u8(0x65, 0x43, 0x21));
    assert_eq!(wide_tail.bg, Rgba::from_rgb_u8(0x65, 0x43, 0x21));

    // Reset only index 1 with OSC 104;1; index 200 must remain custom.
    terminal.write("\x1b]104;1\x1b\\");
    terminal.render(&mut buffer, 0.0);
    let head = buffer.get(0, 0).ok_or("missing cell at (0, 0)")?;
    let wide_tail = buffer.get(2, 0).ok_or("missing cell at (2, 0)")?;
    assert_eq!(head.fg, Rgba::from_256_color(1));
    assert_eq!(head.bg, Rgba::from_rgb_u8(0x65, 0x43, 0x21));
    assert_eq!(wide_tail.bg, Rgba::from_rgb_u8(0x65, 0x43, 0x21));

    // Full OSC 104 resets index 200 back to default as well.
    terminal.write("\x1b]104\x1b\\");
    terminal.render(&mut buffer, 0.0);
    let head = buffer.get(0, 0).ok_or("missing cell at (0, 0)")?;
    let wide_tail = buffer.get(2, 0).ok_or("missing cell at (2, 0)")?;
    assert_eq!(head.bg, Rgba::from_256_color(200));
    assert_eq!(wide_tail.bg, Rgba::from_256_color(200));

    // DECSTR also redraws indexed cells with restored default palette colours.
    terminal.write("\x1b]4;1;rgb:fe/dc/ba\x1b\\");
    terminal.render(&mut buffer, 0.0);
    let head = buffer.get(0, 0).ok_or("missing cell at (0, 0)")?;
    assert_eq!(head.fg, Rgba::from_rgb_u8(0xfe, 0xdc, 0xba));

    terminal.write("\x1b[!p");
    terminal.render(&mut buffer, 0.0);
    let head = buffer.get(0, 0).ok_or("missing cell at (0, 0)")?;
    assert_eq!(head.fg, Rgba::from_256_color(1));

    Ok(())
}

/// OSC 104 resets individual indices, multiple indices, and all indices (both
/// bare `OSC 104` and empty-parameter `OSC 104;`), while ignoring invalid
/// indices without resetting valid entries.
#[test]
fn osc_104_resets_single_multiple_and_all_entries() -> TestResult {
    let (mut terminal, _replies) = new_terminal()?;

    terminal.write("\x1b]4;1;rgb:01/02/03;2;rgb:04/05/06;3;rgb:07/08/09;255;rgb:0a/0b/0c\x07");

    // Reset entries 1 and 3 only.
    terminal.write("\x1b]104;1;3\x07");
    assert_eq!(terminal.palette_color(1), Rgba::from_256_color(1));
    assert_eq!(terminal.palette_color(3), Rgba::from_256_color(3));
    assert_eq!(
        terminal.palette_color(2),
        Rgba::from_rgb_u8(0x04, 0x05, 0x06)
    );
    assert_eq!(
        terminal.palette_color(255),
        Rgba::from_rgb_u8(0x0a, 0x0b, 0x0c)
    );

    // Negative control: invalid OSC 104 indices must neither panic nor wipe
    // remaining custom entries.
    terminal.write("\x1b]104;256;bad;-1\x07");
    assert_eq!(
        terminal.palette_color(2),
        Rgba::from_rgb_u8(0x04, 0x05, 0x06)
    );
    assert_eq!(
        terminal.palette_color(255),
        Rgba::from_rgb_u8(0x0a, 0x0b, 0x0c)
    );

    // Empty parameter (`OSC 104;`) resets every entry.
    terminal.write("\x1b]104;\x1b\\");
    assert_eq!(terminal.palette_color(2), Rgba::from_256_color(2));
    assert_eq!(terminal.palette_color(255), Rgba::from_256_color(255));

    Ok(())
}

/// Negative controls: out-of-range indices, non-numeric indices, malformed
/// specs, and truncated pairs produce no replies, leave palette entries
/// unchanged, and do not block valid subsequent pairs.
#[test]
fn osc_4_ignores_invalid_indices_and_malformed_specs() -> TestResult {
    let (mut terminal, replies) = new_terminal()?;

    let invalid_inputs = [
        "\x1b]4\x1b\\",
        "\x1b]4;1\x1b\\",
        "\x1b]4;256;rgb:11/22/33\x1b\\",
        "\x1b]4;999;?\x1b\\",
        "\x1b]4;-1;rgb:11/22/33\x1b\\",
        "\x1b]4;+1;rgb:11/22/33\x1b\\",
        "\x1b]4;abc;?\x1b\\",
        "\x1b]4;1;not-a-color\x1b\\",
        "\x1b]4;1;rgb:gg/00/00\x1b\\",
        "\x1b]4;1;rgb:+1/22/33\x1b\\",
        "\x1b]4;1;#12345\x1b\\",
    ];
    for input in invalid_inputs {
        terminal.write(input);
    }

    assert_eq!(take_replies(&replies)?, "");
    assert_eq!(terminal.palette_color(0), Rgba::from_256_color(0));
    assert_eq!(terminal.palette_color(1), Rgba::from_256_color(1));
    assert_eq!(terminal.palette_color(255), Rgba::from_256_color(255));

    // A valid pair after invalid pairs in the same OSC 4 sequence still applies.
    terminal.write("\x1b]4;256;rgb:11/22/33;1;bogus;5;rgb:22/44/66\x07");
    assert_eq!(take_replies(&replies)?, "");
    assert_eq!(terminal.palette_color(1), Rgba::from_256_color(1));
    assert_eq!(
        terminal.palette_color(5),
        Rgba::from_rgb_u8(0x22, 0x44, 0x66)
    );

    Ok(())
}
