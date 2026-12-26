use super::*;

const CURRENT_PROFILE_CHILD: &str = "GENESIS_WIDTH_PROFILE_CAPTURE_CHILD";
const CURRENT_PROFILE_MARKER: &str = "GENESIS_WIDTH_PROFILE_CAPTURE_MARKER";
const MUTEX_PROFILE_CHILD: &str = "GENESIS_WIDTH_PROFILE_MUTEX_CHILD";
const MUTEX_PROFILE_MARKER: &str = "GENESIS_WIDTH_PROFILE_MUTEX_MARKER";
const CHAR_OVERRIDE_CHILD: &str = "GENESIS_WIDTH_CHAR_OVERRIDE_CHILD";
const CHAR_OVERRIDE_MARKER: &str = "GENESIS_WIDTH_CHAR_OVERRIDE_MARKER";
const CHILD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const THREAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug)]
struct WidthTestError(String);

impl std::fmt::Display for WidthTestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<std::io::Error> for WidthTestError {
    fn from(error: std::io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<WidthProfileError> for WidthTestError {
    fn from(error: WidthProfileError) -> Self {
        Self(format!("{error:?}"))
    }
}

impl From<std::sync::mpsc::RecvTimeoutError> for WidthTestError {
    fn from(error: std::sync::mpsc::RecvTimeoutError) -> Self {
        Self(error.to_string())
    }
}

impl From<std::sync::mpsc::SendError<()>> for WidthTestError {
    fn from(error: std::sync::mpsc::SendError<()>) -> Self {
        Self(error.to_string())
    }
}

impl From<std::num::ParseIntError> for WidthTestError {
    fn from(error: std::num::ParseIntError) -> Self {
        Self(error.to_string())
    }
}

fn profiled_width(value: &str, method: WidthMethod) -> usize {
    with_width_profile(&WidthProfile::new(method), || display_width(value))
}

fn remove_marker_if_present(path: &std::path::Path) -> Result<(), std::io::Error> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn run_isolated_width_test(
    test_name: &str,
    child_env: &str,
    child_value: &str,
    marker_env: &str,
    marker: &std::path::Path,
    expected_marker: &str,
) -> std::io::Result<String> {
    remove_marker_if_present(marker)?;
    let executable = std::env::current_exe()?;
    let mut child = std::process::Command::new(executable)
        .args(["--exact", test_name, "--nocapture"])
        .env(child_env, child_value)
        .env(marker_env, marker)
        .spawn()?;
    let deadline = std::time::Instant::now() + CHILD_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let kill_result = child.kill();
            let reap_result = child.wait();
            remove_marker_if_present(marker)?;
            if let Err(error) = kill_result
                && error.kind() != std::io::ErrorKind::InvalidInput
            {
                return Err(error);
            }
            let _reaped = reap_result?;
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("isolated width test {test_name} exceeded its deadline"),
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    if !status.success() {
        remove_marker_if_present(marker)?;
        return Err(std::io::Error::other(format!(
            "isolated width test {test_name} failed with {status}"
        )));
    }
    let marker_contents = std::fs::read_to_string(marker)?;
    remove_marker_if_present(marker)?;
    if marker_contents != expected_marker {
        return Err(std::io::Error::other(format!(
            "isolated width test {test_name} wrote marker {marker_contents:?}; expected {expected_marker:?}"
        )));
    }
    Ok(marker_contents)
}

fn wait_for_width_state_attempts(target: usize) -> Result<(), std::io::Error> {
    let deadline = std::time::Instant::now() + THREAD_TIMEOUT;
    while WIDTH_STATE_LOCK_ATTEMPTS.load(Ordering::SeqCst) < target {
        if std::time::Instant::now() >= deadline {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("width-state lock attempt {target} was not observed"),
            ));
        }
        std::thread::yield_now();
    }
    Ok(())
}

#[test]
fn test_ascii_width() {
    with_width_profile(&WidthProfile::new(WidthMethod::WcWidth), || {
        assert_eq!(display_width("hello"), 5);
        assert_eq!(display_width_char('a'), 1);
    });
}

#[test]
fn test_cjk_width() {
    with_width_profile(&WidthProfile::new(WidthMethod::WcWidth), || {
        assert_eq!(display_width("漢字"), 4);
        assert_eq!(display_width_char('漢'), 2);
        assert!(is_wide('漢'));
    });
}

#[test]
fn test_emoji_width() {
    assert_eq!(profiled_width("😀", WidthMethod::WcWidth), 2);
}

#[test]
fn test_text_width_uses_display_width_not_byte_length() {
    with_width_profile(&WidthProfile::new(WidthMethod::WcWidth), || {
        assert_eq!(text_width("中文"), 4);
        assert_eq!("中文".len(), 6);
        assert_ne!(text_width("中文") as usize, "中文".len());
    });
}

#[test]
fn test_width_methods() {
    assert_eq!(profiled_width("①", WidthMethod::WcWidth), 1);
    assert_eq!(profiled_width("①", WidthMethod::Unicode), 2);
}

/// U+1F468 U+200D U+1F469 U+200D U+1F467 — man, woman, girl.
const FAMILY: &str = "👨‍👩‍👧";
/// U+1F468 U+200D U+1F4BC — man + briefcase.
const OFFICE_WORKER: &str = "👨‍💼";
/// U+1F1FA U+1F1F8 — regional indicator pair, no joiner.
const FLAG_US: &str = "🇺🇸";
/// U+1F44B U+1F3FF — waving hand + dark skin tone, no joiner.
const WAVE_DARK: &str = "👋🏿";

#[test]
fn test_no_zwj_measures_family_emoji_by_component() {
    assert_eq!(profiled_width(FAMILY, WidthMethod::WcWidth), 2);
    assert_eq!(profiled_width(FAMILY, WidthMethod::NoZwj), 6);
}

#[test]
fn test_no_zwj_measures_profession_sequence_by_component() {
    assert_eq!(profiled_width(OFFICE_WORKER, WidthMethod::WcWidth), 2);
    assert_eq!(profiled_width(OFFICE_WORKER, WidthMethod::NoZwj), 4);
}

#[test]
fn test_no_zwj_leaves_flags_unchanged() {
    assert_eq!(profiled_width(FLAG_US, WidthMethod::WcWidth), 2);
    assert_eq!(profiled_width(FLAG_US, WidthMethod::NoZwj), 2);
}

#[test]
fn test_no_zwj_leaves_skin_tone_modifiers_unchanged() {
    assert_eq!(profiled_width(WAVE_DARK, WidthMethod::WcWidth), 2);
    assert_eq!(profiled_width(WAVE_DARK, WidthMethod::NoZwj), 2);
}

#[test]
fn test_no_zwj_leaves_plain_text_unchanged() {
    let text = "hello, world! 123 [ok]";
    assert_eq!(profiled_width(text, WidthMethod::NoZwj), 22);
    assert_eq!(profiled_width(text, WidthMethod::WcWidth), 22);
}

#[test]
fn test_no_zwj_char_width_matches_wcwidth() {
    for c in ['a', '漢', '①', '🦀', '\u{200D}', '\u{0301}'] {
        let mut encoded = [0_u8; 4];
        let value = c.encode_utf8(&mut encoded);
        assert_eq!(
            profiled_width(value, WidthMethod::NoZwj),
            profiled_width(value, WidthMethod::WcWidth)
        );
    }
}

#[test]
fn test_three_width_methods_disagree_as_expected() {
    let input = "①👨‍👩‍👧";
    assert_eq!(profiled_width(input, WidthMethod::WcWidth), 3);
    assert_eq!(profiled_width(input, WidthMethod::Unicode), 4);
    assert_eq!(profiled_width(input, WidthMethod::NoZwj), 7);
}

#[test]
fn explicit_width_profile_accepts_literal_127_and_rejects_128() {
    assert_eq!(GraphemeId::MAX_WIDTH, 127);
    let explicit = WidthProfile::new(WidthMethod::NoZwj);
    assert_eq!(
        explicit
            .try_with_override('①', 127)
            .map(|profile| profile.override_for('①')),
        Ok(Some(127))
    );
    assert_eq!(
        explicit.try_with_override('①', 128),
        Err(WidthProfileError::WidthTooLarge {
            width: 128,
            max: 127,
        })
    );
}

#[test]
fn width_profile_scope_is_nested_and_unwind_safe() {
    let outer = WidthProfile::new(WidthMethod::Unicode);
    let inner = WidthProfile::new(WidthMethod::NoZwj);

    with_width_profile(&outer, || {
        assert_eq!(width_method(), WidthMethod::Unicode);
        with_width_profile(&inner, || {
            assert_eq!(width_method(), WidthMethod::NoZwj);
        });
        assert_eq!(width_method(), WidthMethod::Unicode);
        assert_eq!(WidthProfile::current(), Ok(outer.clone()));
        let result = std::panic::catch_unwind(|| {
            with_width_profile(&inner, || {
                std::panic::resume_unwind(Box::new("forced test unwind"));
            });
        });
        assert!(result.is_err());
        assert_eq!(width_method(), WidthMethod::Unicode);
    });
}

#[test]
fn current_profile_validates_globals_in_an_isolated_child() -> std::io::Result<()> {
    let executed = if let Ok(raw_width) = std::env::var(CURRENT_PROFILE_CHILD) {
        let width = raw_width.parse::<usize>().map_err(std::io::Error::other)?;
        clear_width_overrides();
        set_width_method(WidthMethod::Unicode);
        set_width_override('①', width);
        let captured = WidthProfile::current();
        if width == 127 {
            let profile = captured.map_err(|error| std::io::Error::other(format!("{error:?}")))?;
            assert_eq!(profile.method(), WidthMethod::Unicode);
            assert_eq!(profile.override_for('①'), Some(127));
        } else {
            assert_eq!(
                captured,
                Err(WidthProfileError::WidthTooLarge {
                    width: 128,
                    max: 127,
                })
            );
        }
        clear_width_overrides();
        set_width_method(WidthMethod::WcWidth);
        if let Some(marker) = std::env::var_os(CURRENT_PROFILE_MARKER) {
            std::fs::write(marker, &raw_width)?;
        }
        vec![raw_width]
    } else {
        let test_name =
            "unicode::width::tests::current_profile_validates_globals_in_an_isolated_child";
        let mut markers = Vec::with_capacity(2);
        for width in ["127", "128"] {
            let marker = std::env::temp_dir().join(format!(
                "genesis-width-profile-{}-{width}.marker",
                std::process::id()
            ));
            markers.push(run_isolated_width_test(
                test_name,
                CURRENT_PROFILE_CHILD,
                width,
                CURRENT_PROFILE_MARKER,
                &marker,
                width,
            )?);
        }
        markers
    };
    assert!(
        !executed.is_empty(),
        "isolated width profile validation must record at least one verified width"
    );
    Ok(())
}

// Regression for the 2026-08-05 audit: `display_width_char`'s ASCII and
// control fast paths bypassed the global width-override map, so
// `display_width_char('a')` and `display_width("a")` disagreed once an
// override was set on `'a'`. Global overrides are process state, so this
// runs in an isolated child like the other override tests in this file.
#[test]
fn display_width_char_honors_overrides_in_an_isolated_child() -> std::io::Result<()> {
    let marker_value = if std::env::var_os(CHAR_OVERRIDE_CHILD).is_some() {
        clear_width_overrides();
        set_width_method(WidthMethod::WcWidth);
        set_width_override('a', 2);
        assert_eq!(display_width_char('a'), 2);
        assert_eq!(display_width("a"), 2);
        clear_width_overrides();
        set_width_method(WidthMethod::WcWidth);
        if let Some(marker) = std::env::var_os(CHAR_OVERRIDE_MARKER) {
            std::fs::write(marker, "ran")?;
        }
        "ran".to_owned()
    } else {
        let test_name =
            "unicode::width::tests::display_width_char_honors_overrides_in_an_isolated_child";
        let marker = std::env::temp_dir().join(format!(
            "genesis-width-char-override-{}.marker",
            std::process::id()
        ));
        run_isolated_width_test(
            test_name,
            CHAR_OVERRIDE_CHILD,
            "1",
            CHAR_OVERRIDE_MARKER,
            &marker,
            "ran",
        )?
    };
    assert_eq!(marker_value, "ran");
    Ok(())
}

#[test]
fn global_snapshot_mutex_is_coherent_poison_safe_and_bounded() -> Result<(), WidthTestError> {
    let marker_value =
        if std::env::var_os(MUTEX_PROFILE_CHILD).is_some() {
            clear_width_overrides();
            set_width_method(WidthMethod::WcWidth);
            set_width_override('①', 1);
            let (writer_ready_sender, writer_ready_receiver) = std::sync::mpsc::sync_channel(0);
            let (writer_release_sender, writer_release_receiver) = std::sync::mpsc::sync_channel(0);
            let writer = std::thread::spawn(move || {
                let _state = lock_width_state();
                {
                    let mut map = write_width_overrides(width_overrides());
                    map.clear();
                    map.insert('界', 2);
                }
                WIDTH_OVERRIDES_ENABLED.store(true, Ordering::Relaxed);
                if writer_ready_sender.send(()).is_err() || writer_release_receiver.recv().is_err()
                {
                    return false;
                }
                WIDTH_METHOD.store(WIDTH_METHOD_UNICODE, Ordering::Relaxed);
                true
            });
            writer_ready_receiver.recv_timeout(THREAD_TIMEOUT)?;

            let reader_attempt = WIDTH_STATE_LOCK_ATTEMPTS.load(Ordering::SeqCst) + 1;
            let (reader_result_sender, reader_result_receiver) = std::sync::mpsc::sync_channel(0);
            let reader = std::thread::spawn(move || {
                reader_result_sender.send(WidthProfile::current()).is_ok()
            });
            wait_for_width_state_attempts(reader_attempt)?;
            assert!(matches!(
                reader_result_receiver.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            ));

            let active = WidthProfile::new(WidthMethod::NoZwj).try_with_override('Ω', 7)?;
            let attempts_before_active = WIDTH_STATE_LOCK_ATTEMPTS.load(Ordering::SeqCst);
            let (active_result_sender, active_result_receiver) = std::sync::mpsc::sync_channel(0);
            let active_reader = std::thread::spawn(move || {
                let captured = with_width_profile(&active, WidthProfile::current);
                active_result_sender.send(captured).is_ok()
            });
            let active_captured = active_result_receiver.recv_timeout(THREAD_TIMEOUT)??;
            assert_eq!(active_captured.method(), WidthMethod::NoZwj);
            assert_eq!(active_captured.override_for('Ω'), Some(7));
            assert_eq!(
                WIDTH_STATE_LOCK_ATTEMPTS.load(Ordering::SeqCst),
                attempts_before_active
            );
            assert!(
                active_reader.join().map_err(|_| {
                    std::io::Error::other("active-profile reader thread panicked")
                })?
            );

            writer_release_sender.send(())?;
            assert!(
                writer
                    .join()
                    .map_err(|_| { std::io::Error::other("width-state writer thread panicked") })?
            );
            let captured = reader_result_receiver.recv_timeout(THREAD_TIMEOUT)??;
            assert!(reader.join().map_err(|_| {
                std::io::Error::other("blocked width-profile reader thread panicked")
            })?);
            assert_eq!(captured.method(), WidthMethod::Unicode);
            assert_eq!(captured.override_for('①'), None);
            assert_eq!(captured.override_for('界'), Some(2));

            let poisoner = std::thread::spawn(|| {
                let _state = lock_width_state();
                panic!("intentional width-state poison control");
            });
            assert!(poisoner.join().is_err());

            set_width_override('β', 3);
            let after_override = WidthProfile::current()?;
            assert_eq!(after_override.override_for('β'), Some(3));
            set_width_method(WidthMethod::NoZwj);
            let after_method = WidthProfile::current()?;
            assert_eq!(after_method.method(), WidthMethod::NoZwj);
            clear_width_overrides();
            let after_clear = WidthProfile::current()?;
            assert_eq!(after_clear.override_for('β'), None);
            assert!(!after_clear.uses_per_character_strings());

            set_width_method(WidthMethod::WcWidth);
            let held_state = lock_width_state();
            let writer_attempts = WIDTH_STATE_LOCK_ATTEMPTS.load(Ordering::SeqCst) + 2;
            let (writers_done_sender, writers_done_receiver) = std::sync::mpsc::sync_channel(2);
            let method_done = writers_done_sender.clone();
            let method_writer = std::thread::spawn(move || {
                set_width_method(WidthMethod::Unicode);
                method_done.send(()).is_ok()
            });
            let override_writer = std::thread::spawn(move || {
                set_width_override('界', 4);
                writers_done_sender.send(()).is_ok()
            });
            wait_for_width_state_attempts(writer_attempts)?;
            assert!(matches!(
                writers_done_receiver.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            ));
            drop(held_state);
            writers_done_receiver.recv_timeout(THREAD_TIMEOUT)?;
            writers_done_receiver.recv_timeout(THREAD_TIMEOUT)?;
            assert!(method_writer.join().map_err(|_| {
                std::io::Error::other("concurrent width-method writer panicked")
            })?);
            assert!(override_writer.join().map_err(|_| {
                std::io::Error::other("concurrent width-override writer panicked")
            })?);
            let final_profile = WidthProfile::current()?;
            assert_eq!(final_profile.method(), WidthMethod::Unicode);
            assert_eq!(final_profile.override_for('界'), Some(4));

            clear_width_overrides();
            set_width_method(WidthMethod::WcWidth);
            if let Some(marker) = std::env::var_os(MUTEX_PROFILE_MARKER) {
                std::fs::write(marker, "mutex-complete")?;
            }
            "mutex-complete".to_owned()
        } else {
            let test_name =
                "unicode::width::tests::global_snapshot_mutex_is_coherent_poison_safe_and_bounded";
            let marker = std::env::temp_dir().join(format!(
                "genesis-width-profile-mutex-{}.marker",
                std::process::id()
            ));
            run_isolated_width_test(
                test_name,
                MUTEX_PROFILE_CHILD,
                "1",
                MUTEX_PROFILE_MARKER,
                &marker,
                "mutex-complete",
            )?
        };
    assert_eq!(marker_value, "mutex-complete");
    Ok(())
}
