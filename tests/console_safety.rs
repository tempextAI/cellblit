//! Public input and observation boundaries for the shared console.

use cellblit::input::{Event, InputPump, KeyEvent, MAX_PASTE_BUFFER_SIZE};
use cellblit::renderer::GpuExportOptions;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, ImePreedit, InputOptions, InputRenderable, LineNumberOptions,
    LineNumberRenderable, Renderable, RenderableOptions, TextRenderable, create_headless_renderer,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn paste_crosses_read_limit_without_eating_the_next_key() -> TestResult {
    let end = b"\x1b[201~";
    for size in [65_535, 65_536, 65_537, 150_000] {
        let body = "x".repeat(size - 6);
        for split in 0..=end.len() {
            let mut pump = InputPump::new();
            let mut events = Vec::new();
            pump.ingest(format!("\x1b[200~{body}").as_bytes(), &mut events);
            pump.ingest(&end[..split], &mut events);
            pump.ingest(&[&end[split..], b"k"].concat(), &mut events);
            assert_eq!(events.len(), 2, "size {size}, split {split}");
            let Event::Paste(paste) = &events[0].event else {
                return Err("expected one complete paste".into());
            };
            assert_eq!(paste.content().len(), body.len());
            assert_eq!(paste.content(), body);
            assert_eq!(events[1].event, Event::Key(KeyEvent::char('k')));
            assert_eq!(pump.pending_bytes(), b"");
        }
    }
    Ok(())
}

#[test]
fn cancelling_a_paste_releases_the_next_key() {
    let mut pump = InputPump::new();
    let mut events = Vec::new();
    pump.ingest(b"\x1b[200~unfinished", &mut events);
    assert!(events.is_empty());
    pump.clear();
    pump.ingest(b"q", &mut events);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, Event::Key(KeyEvent::char('q')));

    let now = std::time::Instant::now();
    pump.ingest(b"\x1b", &mut events);
    assert!(pump.release_lone_escape_at(now, true).is_empty());
    let esc = pump.release_lone_escape_at(now + cellblit::input::LONE_ESC_DELAY, false);
    assert_eq!(esc.len(), 1);
    assert_eq!(
        esc[0].event,
        Event::Key(KeyEvent::key(cellblit::input::KeyCode::Esc))
    );
    // The probe filter can also hold a fragmented start marker.
    let mut filter = cellblit::terminal::CapabilityQueryState::new();
    assert!(pump.ingest_filtered(b"\x1b[20", &mut filter).is_empty());
    pump.clear_filtered(&mut filter);
    let next = pump.ingest_filtered(b"0~q", &mut filter);
    assert_eq!(next.len(), 3);
    assert_eq!(next[2].event, Event::Key(KeyEvent::char('q')));

    // A complete malformed report after cancellation cannot block later keys.
    events.clear();
    pump.ingest(b"\x1b[8;99999;1tk", &mut events);
    assert_eq!(pump.pending_bytes(), b"");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, Event::Key(KeyEvent::char('k')));
}

#[test]
fn oversized_paste_discards_through_the_split_terminator() {
    let mut pump = InputPump::new();
    let mut events = Vec::new();
    pump.ingest(b"\x1b[200~", &mut events);
    pump.ingest(&vec![b'x'; MAX_PASTE_BUFFER_SIZE + 1], &mut events);
    pump.ingest(b"\x1b[200~not keys\r\x1b[20", &mut events);
    assert!(events.is_empty());
    pump.ingest(b"1~q", &mut events);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, Event::Key(KeyEvent::char('q')));
    assert_eq!(pump.pending_bytes(), b"");
    assert_eq!(pump.take_paste_overflows(), 1);
    assert_eq!(pump.take_paste_overflows(), 0);

    events.clear();
    pump.ingest(b"\x1b[200~", &mut events);
    pump.ingest(&vec![b'a'; MAX_PASTE_BUFFER_SIZE], &mut events);
    for byte in b"\x1b[201~k" {
        pump.ingest(std::slice::from_ref(byte), &mut events);
    }
    assert_eq!(events.len(), 2);
    assert!(
        matches!(&events[0].event, Event::Paste(paste) if paste.content().len() == MAX_PASTE_BUFFER_SIZE)
    );
    assert_eq!(events[1].event, Event::Key(KeyEvent::char('k')));
    assert_eq!(pump.take_paste_overflows(), 0);

    // An idle read ends overlong control discard, never paste discard.
    events.clear();
    pump.ingest(b"\x1bP", &mut events);
    pump.ingest(&vec![b'x'; 70_000], &mut events);
    assert!(
        pump.release_lone_escape_at(std::time::Instant::now(), false)
            .is_empty()
    );
    pump.ingest(b"q", &mut events);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event, Event::Key(KeyEvent::char('q')));
}

fn wrapped_input(renderer: &mut CliRenderer, buffered: bool) {
    let mut field = InputRenderable::new_secure(
        "field",
        RenderableOptions::default(),
        InputOptions {
            value: "private-token".into(),
            ..InputOptions::default()
        },
    );
    field.set_revealed(true);
    field.focus();
    field.set_ime_preedit(ImePreedit::new("draft"));
    let mut wrapper =
        LineNumberRenderable::with_target("numbered", field, LineNumberOptions::default());
    wrapper.set_width(Some(36));
    wrapper.set_height(Some(1));
    wrapper.set_buffered(buffered);
    renderer.root().add(Box::new(wrapper));
    renderer.root().add(Box::new(TextRenderable::new(
        "label",
        "Account",
        RenderableOptions {
            top: 2,
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
    )));
    renderer.set_reuse_clean_frames(true);
}

#[test]
fn protected_exports_cover_wrapped_input_and_leave_live_paint_intact() -> TestResult {
    for buffered in [false, true] {
        let writer = CliRenderer::with_terminal_unmanaged_writer(
            CliRendererConfig {
                width: 40,
                height: 4,
                ..CliRendererConfig::default()
            },
            Box::new(Vec::new()),
        )?;
        for mut renderer in [create_headless_renderer(40, 4), writer] {
            wrapped_input(&mut renderer, buffered);
            // The first live frame after a protected export must also replace
            // the mask when the consumer requests only changed cells.
            for options in [
                GpuExportOptions::full(),
                GpuExportOptions::full().with_redact_secure_inputs(true),
                GpuExportOptions::damaged_only().with_redact_secure_inputs(true),
                GpuExportOptions::damaged_only(),
            ] {
                let redact = options.redact_secure_inputs;
                let frame = renderer.render_frame_export(options)?;
                let text: String = frame
                    .text_runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect();
                assert!(text.contains("Account"));
                assert_eq!(text.contains("private-token"), !redact);
                assert_eq!(text.contains("draft"), !redact);
                if redact {
                    assert!(text.contains(InputRenderable::DEFAULT_MASK_CHAR));
                }
            }
            // A live effect remembers the previous frame. It must not be
            // invoked on the export with that private frame still in memory.
            let mut previous = None;
            renderer.add_post_process_fn(move |buffer, _| {
                if let Some(old) = previous.replace(buffer.clone()) {
                    *buffer = old;
                }
            });
            let frame = renderer
                .render_frame_export(GpuExportOptions::full().with_redact_secure_inputs(true))?;
            let text: String = frame
                .text_runs
                .iter()
                .map(|run| run.text.as_str())
                .collect();
            assert!(text.contains("Account"));
            assert!(!text.contains("private-token") && !text.contains("draft"));
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejected_stdin_log_paths_preserve_existing_content() -> TestResult {
    use cellblit::input::StdinLog;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("capture");
    fs::write(&path, b"keep")?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    assert!(StdinLog::create(&path).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let alias = dir.path().join("alias");
    symlink(&path, &alias)?;
    assert!(StdinLog::create(&alias).is_err());
    fs::remove_file(&alias)?;
    fs::hard_link(&path, &alias)?;
    assert!(StdinLog::create(&path).is_err());
    assert_eq!(fs::read(&path)?, b"keep");
    fs::remove_file(alias)?;
    StdinLog::create(&path)?.record(b"ok");
    assert_eq!(fs::read(path)?, b"ok");
    Ok(())
}

#[test]
fn sensitive_filter_stops_raw_capture() -> TestResult {
    use cellblit::input::STDIN_LOG_ENV;
    const CHILD: &str = "OTUI_TEST_PRIVATE_FILTER";
    if std::env::var_os(CHILD).is_some() {
        let mut pump = InputPump::new();
        let mut renderer = create_headless_renderer(40, 4);
        let _ = pump.ingest_filtered(b"public", &mut renderer);
        wrapped_input(&mut renderer, true);
        let keys = pump.ingest_filtered(b"private", &mut renderer);
        assert_eq!(keys.len(), 7);
        let mut private = InputPump::new_private();
        let mut plain = create_headless_renderer(40, 4);
        assert_eq!(private.ingest_filtered(b"not logged", &mut plain).len(), 10);
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let log = dir.path().join("capture");
    let status = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "sensitive_filter_stops_raw_capture"])
        .env(CHILD, "1")
        .env(STDIN_LOG_ENV, &log)
        .status()?;
    assert!(status.success());
    assert_eq!(std::fs::read(log)?, b"public");
    Ok(())
}
