//! Terminal detection from the environment: `Capabilities::detect()` under
//! the Rex terminal (`TERM_PROGRAM=rex`), under an inherited
//! `KITTY_WINDOW_ID`, and for Kitty image placement under versioned terminal
//! capability profiles.
//!
//! Each row runs `detect()` in a child copy of this test binary with a
//! cleared environment plus the row's variables. The child reads only what
//! the row sets, so the host's `SSH_CONNECTION`, `TMUX` or `KITTY_WINDOW_ID`
//! cannot change the result, and no test calls `std::env::set_var`.

use cellblit::retained::SurfacePlacement;
use cellblit::terminal::Capabilities;
use cellblit::unicode::{WidthMethod, display_width_with_method};
use std::io::{self, Write};
use std::process::Command;

const CHILD_ENV: &str = "OPENTUI_ENV_DETECTION_CHILD";
const PTY_BORDER_CHILD_ENV: &str = "OPENTUI_PTY_BORDER_CHILD";
const PTY_BORDER_CJK_CONTROL_ENV: &str = "OPENTUI_PTY_BORDER_CJK_CONTROL";

type EnvVars<'a> = &'a [(&'a str, &'a str)];

/// 23 box-drawing, block-element, and UI punctuation glyphs that are East Asian
/// Ambiguous (width 1 in every modern Western/UTF-8 terminal, width 2 under CJK
/// `WidthMethod::Unicode`).
const BOX_AND_UI_SAMPLE: &str = "─│┌┐└┘╭╮╰╯├┤┬┴┼█░▒▓·•…→";
const BOX_AND_UI_EXPECTED_WIDTH: usize = 23;
const FAMILY_ZWJ: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";

/// Runs `Capabilities::detect()` in a child with only `vars` set and
/// returns the child's `caps ...` line.
fn detect_in(vars: &[(&str, &str)]) -> io::Result<String> {
    let output = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "env_detection_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env_clear()
        .env(CHILD_ENV, "1")
        .envs(vars.iter().copied())
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "child detection test failed: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    stdout
        .lines()
        .find_map(|line| line.find("caps ").map(|at| line[at..].to_owned()))
        .ok_or_else(|| io::Error::other(format!("no caps line in child output: {stdout}")))
}

/// One `name=<value>` value from a `caps ...` line.
fn value<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split_whitespace()
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
}

/// One `name=<bool>` value from a `caps ...` line.
fn field(line: &str, name: &str) -> Option<bool> {
    value(line, name).and_then(|value| value.parse().ok())
}

#[test]
fn rex_turns_on_links_and_kitty_images() -> io::Result<()> {
    let caps = detect_in(&[("TERM", "xterm-256color"), ("TERM_PROGRAM", "rex")])?;
    assert_eq!(field(&caps, "hyperlinks"), Some(true), "{caps}");
    assert_eq!(field(&caps, "kitty_graphics"), Some(true), "{caps}");
    assert_eq!(field(&caps, "kitty"), Some(false), "{caps}");
    Ok(())
}

#[test]
fn rex_started_from_a_kitty_window_does_not_name_kitty() -> io::Result<()> {
    let caps = detect_in(&[
        ("TERM", "xterm-256color"),
        ("TERM_PROGRAM", "rex"),
        ("KITTY_WINDOW_ID", "1"),
    ])?;
    assert_eq!(field(&caps, "kitty"), Some(false), "{caps}");
    assert_eq!(
        field(&caps, "kitty_unicode_placeholders"),
        Some(false),
        "{caps}"
    );
    assert_eq!(field(&caps, "kitty_keyboard"), Some(false), "{caps}");
    assert_eq!(field(&caps, "hyperlinks"), Some(true), "{caps}");
    Ok(())
}

#[test]
fn rex_inside_tmux_sends_no_links() -> io::Result<()> {
    let caps = detect_in(&[
        ("TERM", "tmux-256color"),
        ("TMUX", "/tmp/tmux-501/default,1,0"),
        ("TERM_PROGRAM", "rex"),
    ])?;
    assert_eq!(field(&caps, "tmux"), Some(true), "{caps}");
    assert_eq!(field(&caps, "hyperlinks"), Some(false), "{caps}");
    assert_eq!(field(&caps, "kitty"), Some(false), "{caps}");
    Ok(())
}

#[test]
fn kitty_started_inside_rex_still_names_kitty() -> io::Result<()> {
    let caps = detect_in(&[
        ("TERM", "xterm-kitty"),
        ("TERM_PROGRAM", "rex"),
        ("KITTY_WINDOW_ID", "1"),
    ])?;
    assert_eq!(field(&caps, "kitty"), Some(true), "{caps}");
    assert_eq!(
        field(&caps, "kitty_unicode_placeholders"),
        Some(true),
        "{caps}"
    );
    assert_eq!(field(&caps, "hyperlinks"), Some(true), "{caps}");
    Ok(())
}

#[test]
fn kitty_window_id_without_rex_still_names_kitty() -> io::Result<()> {
    let caps = detect_in(&[("TERM", "xterm-256color"), ("KITTY_WINDOW_ID", "1")])?;
    assert_eq!(field(&caps, "kitty"), Some(true), "{caps}");
    assert_eq!(field(&caps, "kitty_keyboard"), Some(true), "{caps}");
    assert_eq!(
        field(&caps, "kitty_unicode_placeholders"),
        Some(true),
        "{caps}"
    );
    Ok(())
}

/// The `GenTerm` environment a pane sets, with `version` as
/// `TERM_PROGRAM_VERSION`.
const fn genterm(version: &str) -> [(&str, &str); 4] {
    [
        ("TERM", "xterm-256color"),
        ("TERM_PROGRAM", "GenTerm"),
        ("TERM_PROGRAM_VERSION", version),
        ("GENTERM_ENV", "1"),
    ]
}

#[test]
fn genterm_0_4_53_draws_pictures_through_placeholders() -> io::Result<()> {
    let caps = detect_in(&genterm("0.4.53"))?;
    assert_eq!(
        field(&caps, "kitty_unicode_placeholders"),
        Some(true),
        "{caps}"
    );
    assert_eq!(value(&caps, "auto_placement"), Some("virtual"), "{caps}");
    assert_eq!(field(&caps, "kitty"), Some(false), "{caps}");
    assert_eq!(field(&caps, "kitty_graphics"), Some(true), "{caps}");
    Ok(())
}

#[test]
fn genterm_versions_compare_as_numbers() -> io::Result<()> {
    let caps = detect_in(&genterm("0.4.100"))?;
    assert_eq!(
        field(&caps, "kitty_unicode_placeholders"),
        Some(true),
        "{caps}"
    );
    assert_eq!(value(&caps, "auto_placement"), Some("virtual"), "{caps}");
    assert_eq!(field(&caps, "kitty"), Some(false), "{caps}");
    Ok(())
}

#[test]
fn genterm_before_0_4_53_keeps_direct_placements() -> io::Result<()> {
    let caps = detect_in(&genterm("0.4.52"))?;
    assert_eq!(
        field(&caps, "kitty_unicode_placeholders"),
        Some(false),
        "{caps}"
    );
    assert_eq!(value(&caps, "auto_placement"), Some("direct"), "{caps}");
    assert_eq!(field(&caps, "kitty_graphics"), Some(true), "{caps}");
    Ok(())
}

#[test]
fn genterm_env_without_genterm_version_keeps_direct_placements() -> io::Result<()> {
    let other_program = detect_in(&[
        ("TERM", "xterm-256color"),
        ("GENTERM_ENV", "1"),
        ("TERM_PROGRAM", "WezTerm"),
        ("TERM_PROGRAM_VERSION", "20240203-110809-5046fc22"),
    ])?;
    assert_eq!(
        field(&other_program, "kitty_unicode_placeholders"),
        Some(false),
        "{other_program}"
    );
    assert_eq!(
        value(&other_program, "auto_placement"),
        Some("direct"),
        "{other_program}"
    );
    let no_version = detect_in(&[
        ("TERM", "xterm-256color"),
        ("GENTERM_ENV", "1"),
        ("TERM_PROGRAM", "GenTerm"),
    ])?;
    assert_eq!(
        field(&no_version, "kitty_unicode_placeholders"),
        Some(false),
        "{no_version}"
    );
    assert_eq!(
        value(&no_version, "auto_placement"),
        Some("direct"),
        "{no_version}"
    );
    Ok(())
}

/// The child half of every row: prints what `detect()` found and the
/// placement `SurfacePlacement::Auto` picks from it. Without the marker it
/// returns at once, so the normal test run skips it.
#[test]
fn env_detection_child() -> io::Result<()> {
    if std::env::var_os(CHILD_ENV).is_none() {
        eprintln!("GATE-SKIP:env_detection_child:{CHILD_ENV} unset");
        return Ok(());
    }
    let caps = Capabilities::detect();
    let placement = if SurfacePlacement::Auto.resolve(&caps) == SurfacePlacement::KittyVirtual {
        "virtual"
    } else {
        "direct"
    };
    let box_width = display_width_with_method(BOX_AND_UI_SAMPLE, caps.width_method);
    let zwj_width = display_width_with_method(FAMILY_ZWJ, caps.width_method);
    writeln!(
        io::stdout().lock(),
        "caps hyperlinks={} kitty_graphics={} kitty={} kitty_keyboard={} kitty_unicode_placeholders={} tmux={} width_method={:?} box_width={} zwj_width={} auto_placement={placement}",
        caps.hyperlinks,
        caps.kitty_graphics,
        caps.kitty,
        caps.kitty_keyboard,
        caps.kitty_unicode_placeholders,
        caps.tmux,
        caps.width_method,
        box_width,
        zwj_width
    )?;
    Ok(())
}

#[test]
fn modern_terminals_keep_single_cell_box_drawing_and_never_select_cjk_unicode() -> io::Result<()> {
    // Negative control: WidthMethod::Unicode (East Asian Ambiguous = 2) doubles
    // box-drawing and block glyphs, which would break borders on real terminals.
    assert!(
        display_width_with_method(BOX_AND_UI_SAMPLE, WidthMethod::Unicode)
            > BOX_AND_UI_EXPECTED_WIDTH,
        "negative control: WidthMethod::Unicode must exceed single-cell width for box glyphs"
    );

    let cases: &[(&str, EnvVars<'_>, &str)] = &[
        ("GenTerm", &genterm("0.4.53"), "WcWidth"),
        (
            "iTerm2",
            &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "iTerm.app")],
            "WcWidth",
        ),
        (
            "kitty",
            &[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "1")],
            "WcWidth",
        ),
        (
            "WezTerm",
            &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "WezTerm")],
            "WcWidth",
        ),
        (
            "Ghostty 1.2",
            &[
                ("TERM", "xterm-ghostty"),
                ("TERM_PROGRAM", "ghostty"),
                ("TERM_PROGRAM_VERSION", "1.2.0"),
            ],
            "WcWidth",
        ),
        (
            "Ghostty 1.3",
            &[
                ("TERM", "xterm-ghostty"),
                ("TERM_PROGRAM", "ghostty"),
                ("TERM_PROGRAM_VERSION", "1.3.0"),
            ],
            "UnicodeWide",
        ),
        (
            "Alacritty",
            &[("TERM", "alacritty"), ("TERM_PROGRAM", "Alacritty")],
            "WcWidth",
        ),
        ("foot", &[("TERM", "foot")], "WcWidth"),
        (
            "rex",
            &[("TERM", "xterm-rex"), ("TERM_PROGRAM", "rex")],
            "WcWidth",
        ),
        (
            "VSCode",
            &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "vscode")],
            "WcWidth",
        ),
        (
            "Zed",
            &[("TERM", "xterm-256color"), ("TERM_PROGRAM", "zed")],
            "WcWidth",
        ),
        (
            "OPENTUI_FORCE_UNICODE",
            &[
                ("TERM", "tmux-256color"),
                ("TMUX", "/tmp/tmux-501/default,1,0"),
                ("OPENTUI_FORCE_UNICODE", "1"),
            ],
            "WcWidth",
        ),
    ];

    for (label, vars, expected_method) in cases {
        let caps = detect_in(vars)?;
        assert_ne!(
            value(&caps, "width_method"),
            Some("Unicode"),
            "{label} must never auto-select WidthMethod::Unicode (width_cjk): {caps}"
        );
        assert_eq!(
            value(&caps, "width_method"),
            Some(*expected_method),
            "{label} width_method mismatch: {caps}"
        );
        assert_eq!(
            value(&caps, "box_width"),
            Some("23"),
            "{label} must keep box-drawing and UI glyphs single-cell: {caps}"
        );
        assert_eq!(
            value(&caps, "zwj_width"),
            Some("2"),
            "{label} must keep ZWJ emoji clustered to 2 cells: {caps}"
        );
    }
    Ok(())
}

#[test]
fn legacy_and_mux_terminals_select_no_zwj_with_single_cell_borders() -> io::Result<()> {
    let cases: &[(&str, EnvVars<'_>)] = &[
        (
            "tmux",
            &[
                ("TERM", "tmux-256color"),
                ("TMUX", "/tmp/tmux-501/default,1,0"),
                ("TERM_PROGRAM", "GenTerm"),
            ],
        ),
        (
            "screen",
            &[
                ("TERM", "screen-256color"),
                ("STY", "1234.pts-0.host"),
                ("TERM_PROGRAM", "GenTerm"),
            ],
        ),
        ("zellij", &[("TERM", "xterm-256color"), ("ZELLIJ", "0")]),
        (
            "Apple_Terminal",
            &[
                ("TERM", "xterm-256color"),
                ("TERM_PROGRAM", "Apple_Terminal"),
            ],
        ),
        (
            "rxvt",
            &[
                ("TERM", "rxvt-unicode-256color"),
                ("TERM_PROGRAM", "ghostty"),
                ("TERM_PROGRAM_VERSION", "1.3.0"),
            ],
        ),
        (
            "OPENTUI_FORCE_WCWIDTH",
            &[("TERM", "xterm-kitty"), ("OPENTUI_FORCE_WCWIDTH", "1")],
        ),
        (
            "OPENTUI_FORCE_NO_ZWJ",
            &[("TERM", "xterm-kitty"), ("OPENTUI_FORCE_NO_ZWJ", "1")],
        ),
        (
            "OPENTUI_FORCE_NOZWJ",
            &[("TERM", "xterm-kitty"), ("OPENTUI_FORCE_NOZWJ", "1")],
        ),
    ];

    for (label, vars) in cases {
        let caps = detect_in(vars)?;
        assert_eq!(
            value(&caps, "width_method"),
            Some("NoZwj"),
            "{label} must select WidthMethod::NoZwj: {caps}"
        );
        assert_eq!(
            value(&caps, "box_width"),
            Some("23"),
            "{label} must keep box-drawing glyphs single-cell: {caps}"
        );
        assert_eq!(
            value(&caps, "zwj_width"),
            Some("6"),
            "{label} must split ZWJ sequences into component widths: {caps}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn pty_border_child() -> io::Result<()> {
    use cellblit::renderer::{Renderer, RendererOptions};
    use cellblit::style::Style;
    use cellblit::unicode::set_width_method;

    if std::env::var_os(PTY_BORDER_CHILD_ENV).is_none() {
        eprintln!("GATE-SKIP:pty_border_child:{PTY_BORDER_CHILD_ENV} unset");
        return Ok(());
    }

    let mut renderer = Renderer::new_with_options(80, 24, RendererOptions::default())?;
    // Simulate a terminal answering DECRPM 2027 (mode supported) + XTVERSION GenTerm,
    // then force one empty present so `take_capabilities_changed` applies the reply's
    // width method before we draw the borders.
    let _ = renderer.filter_input(b"\x1b[?2027;1$y\x1bP>|GenTerm 0.4.53\x1b\\");
    renderer.present()?;
    if std::env::var_os(PTY_BORDER_CJK_CONTROL_ENV).is_some() {
        set_width_method(WidthMethod::Unicode);
    }

    let top_border = format!("╭{}╮", "─".repeat(78));
    let mid_row = format!("│{}│", " ".repeat(78));
    let bottom_border = format!("╰{}╯", "─".repeat(78));
    let divider = "─".repeat(78);

    {
        let buf = renderer.buffer();
        buf.draw_text(0, 0, &top_border, Style::NONE);
        buf.draw_text(0, 1, &mid_row, Style::NONE);
        buf.draw_text(0, 2, &bottom_border, Style::NONE);
        buf.draw_text(0, 3, &divider, Style::NONE);
    }
    renderer.present()?;
    renderer.cleanup()?;
    Ok(())
}

#[cfg(unix)]
fn run_pty_border_render(extra_env: &[(&str, &str)]) -> io::Result<vt100::Parser> {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::io::Read;

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| io::Error::other(format!("openpty failed: {err}")))?;

    let exe = std::env::current_exe()?;
    let mut cmd = CommandBuilder::new(exe);
    cmd.args([
        "--exact",
        "pty_border_child",
        "--nocapture",
        "--test-threads=1",
    ]);
    cmd.env_clear();
    cmd.env(PTY_BORDER_CHILD_ENV, "1");
    cmd.env("TERM", "xterm-256color");
    cmd.env("TERM_PROGRAM", "GenTerm");
    cmd.env("TERM_PROGRAM_VERSION", "0.4.53");
    cmd.env("GENTERM_ENV", "1");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("LANG", "en_US.UTF-8");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|err| io::Error::other(format!("spawn_command failed: {err}")))?;
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|err| io::Error::other(format!("try_clone_reader failed: {err}")))?;
    let reader_handle = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => bytes.extend_from_slice(&buf[..n]),
            }
        }
        bytes
    });

    let status = child
        .wait()
        .map_err(|err| io::Error::other(format!("wait failed: {err}")))?;
    drop(pair.master);
    let output = reader_handle
        .join()
        .map_err(|_| io::Error::other("pty reader thread panicked"))?;

    if !status.success() {
        return Err(io::Error::other(format!(
            "pty_border_child exited non-zero: {status:?}\n{}",
            String::from_utf8_lossy(&output)
        )));
    }

    let mut parser = vt100::Parser::new(
        std::num::NonZeroU16::new(24).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(80).unwrap_or(std::num::NonZeroU16::MIN),
        0,
    );
    // Strip alt-screen exit (\x1b[?1049l) so the rendered alt-screen frame stays
    // visible on the vt100 screen for cell inspection.
    let alt_exit = b"\x1b[?1049l";
    let frame_slice = output
        .windows(alt_exit.len())
        .rposition(|window| window == alt_exit)
        .map_or(output.as_slice(), |idx| &output[..idx]);
    parser.process(frame_slice);
    Ok(parser)
}

#[cfg(unix)]
#[test]
fn genterm_pty_box_borders_and_dividers_stay_single_cell() -> io::Result<()> {
    let parser = run_pty_border_render(&[])?;
    let screen = parser.screen();
    let row0 = screen.rows(0, 80).next().unwrap_or_default();
    let row3 = screen.rows(0, 80).nth(3).unwrap_or_default();
    let row0_dashes = row0.chars().filter(|&c| c == '─').count();
    let row3_dashes = row3.chars().filter(|&c| c == '─').count();

    assert!(
        row0.starts_with('╭') && row0.ends_with('╮'),
        "top border corners must span full 80 cols under GenTerm PTY, got: {row0:?}"
    );
    assert_eq!(
        row0_dashes, 78,
        "top border must draw all 78 ─ cells under GenTerm PTY, got {row0_dashes}: {row0:?}"
    );
    assert_eq!(
        row3_dashes, 78,
        "78-col divider must draw all 78 ─ cells under GenTerm PTY, got {row3_dashes}: {row3:?}"
    );

    // Negative control: explicitly forcing WidthMethod::Unicode (width_cjk)
    // halves the 78-column divider to 39 cells and clips the right corner.
    let broken = run_pty_border_render(&[(PTY_BORDER_CJK_CONTROL_ENV, "1")])?;
    let broken_screen = broken.screen();
    let broken_row3 = broken_screen.rows(0, 80).nth(3).unwrap_or_default();
    let broken_dashes = broken_row3.chars().filter(|&c| c == '─').count();
    assert!(
        broken_dashes < 78,
        "negative control: WidthMethod::Unicode must visibly halve the 78-col divider, got {broken_dashes}"
    );
    Ok(())
}
