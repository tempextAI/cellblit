use super::*;

#[test]
fn border_width_validation_rejects_profiled_wide_glyph() -> Result<(), WidthProfileError> {
    let profile =
        WidthProfile::new(crate::unicode::WidthMethod::WcWidth).try_with_override('┌', 2)?;
    let options = BoxWidgetOptions {
        border: true,
        border_style: BoxBorderStyle::Single,
        ..Default::default()
    };
    let result =
        crate::unicode::with_width_profile(&profile, || validate_border_glyph_widths(&options));
    assert!(matches!(
        result,
        Err(TerminalHostError::InvalidBorderGlyphWidth {
            glyph: '┌',
            width: 2
        })
    ));
    Ok(())
}

#[test]
fn checked_width_helpers_reject_unrepresentable_global_widths()
-> Result<(), Box<dyn std::error::Error>> {
    const CHILD: &str = "GENESIS_HOST_CHECKED_WIDTH_CHILD";
    if std::env::var_os(CHILD).is_some() {
        crate::unicode::clear_width_overrides();
        crate::unicode::set_width_method(crate::unicode::WidthMethod::WcWidth);
        crate::unicode::set_width_override('Ω', usize::from(GraphemeId::MAX_WIDTH) + 1);
        assert_eq!(
            checked_text_cluster_width("Ω")?,
            u64::from(GraphemeId::MAX_WIDTH) + 1
        );
        assert!(matches!(
            checked_rendered_cluster_width("Ω"),
            Err(TerminalHostError::WidthProfile(
                WidthProfileError::WidthTooLarge {
                    width: 128,
                    max: 127
                }
            ))
        ));
        assert!(matches!(
            profiled_text_work("Ω"),
            Err(TerminalHostError::WidthProfile(
                WidthProfileError::WidthTooLarge {
                    width: 128,
                    max: 127
                }
            ))
        ));
        assert_eq!(checked_unicode_width("Ω")?, 128);
        crate::unicode::clear_width_overrides();
        return Ok(());
    }

    let executable = std::env::current_exe()?;
    let test_name = test_path(
        module_path!(),
        "checked_width_helpers_reject_unrepresentable_global_widths",
    );
    let output = std::process::Command::new(executable)
        .args(["--exact", test_name.as_str(), "--nocapture"])
        .env(CHILD, "1")
        .output()?;
    // A wrong test name runs no test and still exits 0, so the status alone
    // proves nothing: the child must report the one test it ran.
    let ran_one_test = String::from_utf8_lossy(&output.stdout).contains("1 passed");
    assert!(
        output.status.success() && ran_one_test,
        "isolated checked-width child failed with {} (ran one test: {ran_one_test})",
        output.status
    );
    Ok(())
}

#[test]
fn current_profile_commit_is_checked_in_an_isolated_child() -> Result<(), Box<dyn std::error::Error>>
{
    if std::env::var_os(HOST_PROFILE_CHILD).is_some() {
        crate::unicode::clear_width_overrides();
        crate::unicode::set_width_method(crate::unicode::WidthMethod::WcWidth);
        crate::unicode::set_width_override('界', 127);

        let mut host = TerminalHost::new();
        host.replace_document(document(vec![text("captured", "界X")], Rgba::BLACK))?;
        let revision = host.revision();
        assert_eq!(host.width_profile().override_for('界'), Some(127));

        crate::unicode::set_width_override('界', 128);
        let rejected = host.replace_document(document(vec![text("next", "N")], Rgba::RED));
        assert_eq!(
            rejected,
            Err(TerminalHostError::WidthProfile(
                WidthProfileError::WidthTooLarge {
                    width: 128,
                    max: 127,
                }
            ))
        );
        assert_eq!(host.revision(), revision);
        assert_eq!(host.width_profile().override_for('界'), Some(127));

        let mut buffer = OptimizedBuffer::new(130, 1);
        render(&host, &mut buffer);
        let Some(CellContent::Grapheme(id)) = content_at(&buffer, 0, 0) else {
            return Err(std::io::Error::other("captured text was not pooled").into());
        };
        assert_eq!(id.width(), 127);
        assert_eq!(content_at(&buffer, 127, 0), Some(CellContent::Char('X')));
        assert_eq!(buffer.get(0, 0).map(|cell| cell.bg), Some(Rgba::BLACK));

        crate::unicode::clear_width_overrides();
        crate::unicode::set_width_method(crate::unicode::WidthMethod::WcWidth);
        if let Some(marker) = std::env::var_os(HOST_PROFILE_MARKER) {
            std::fs::write(marker, "ran")?;
        }
        return Ok(());
    }

    let test_name = test_path(
        module_path!(),
        "current_profile_commit_is_checked_in_an_isolated_child",
    );
    let marker = std::env::temp_dir().join(format!(
        "genesis-host-profile-{}.marker",
        std::process::id()
    ));
    match std::fs::remove_file(&marker) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let executable = std::env::current_exe()?;
    let mut child = std::process::Command::new(executable)
        .args(["--exact", test_name.as_str(), "--nocapture"])
        .env(HOST_PROFILE_CHILD, "1")
        .env(HOST_PROFILE_MARKER, &marker)
        .spawn()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let kill_result = child.kill();
            let reap_result = child.wait();
            let _removed = std::fs::remove_file(&marker);
            if let Err(error) = kill_result
                && error.kind() != std::io::ErrorKind::InvalidInput
            {
                return Err(error.into());
            }
            let _reaped = reap_result?;
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "isolated host profile child exceeded its deadline",
            )
            .into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    if !status.success() {
        let _removed = std::fs::remove_file(&marker);
        return Err(std::io::Error::other(format!(
            "isolated host profile child failed with {status}"
        ))
        .into());
    }
    let marker_contents = std::fs::read_to_string(&marker)?;
    std::fs::remove_file(marker)?;
    assert_eq!(marker_contents, "ran");
    Ok(())
}

#[test]
fn titled_bordered_box_caches_profile_widths_and_exercises_title_fit()
-> Result<(), Box<dyn std::error::Error>> {
    let profile = WidthProfile::new(crate::unicode::WidthMethod::WcWidth)
        .try_with_override('┌', 1)?
        .try_with_override('界', 1)?;
    let conflicting =
        WidthProfile::new(crate::unicode::WidthMethod::WcWidth).try_with_override('┌', 2)?;
    let titled = box_node(
        "titled",
        RenderableOptions {
            width: Some(10),
            height: Some(3),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            border_style: BoxBorderStyle::Single,
            title: Some("界".to_owned()),
            ..Default::default()
        },
        Vec::new(),
    );
    let mut host = TerminalHost::new();
    host.replace_document_with_profile(document(vec![titled], Rgba::BLACK), profile)?;

    let mut buffer = OptimizedBuffer::new(12, 4);
    render(&host, &mut buffer);
    assert_eq!(resolved_grapheme_at(&buffer, 0, 0).as_deref(), Some("┌"));
    assert_eq!(
        buffer.get(0, 0).map(crate::cell::Cell::display_width),
        Some(1)
    );
    crate::unicode::with_width_profile(&conflicting, || {
        assert_eq!(
            buffer.get(0, 0).map(crate::cell::Cell::display_width),
            Some(1)
        );
    });
    assert_eq!(resolved_grapheme_at(&buffer, 2, 0).as_deref(), Some("界"));
    assert_eq!(
        buffer.get(2, 0).map(crate::cell::Cell::display_width),
        Some(1)
    );
    assert_eq!(crate::unicode::display_width_char('┌'), 1);
    assert_eq!(crate::unicode::display_width("界"), 2);
    Ok(())
}

#[test]
fn oversized_title_is_accepted_and_omitted_when_box_cannot_fit_it()
-> Result<(), Box<dyn std::error::Error>> {
    let profile =
        WidthProfile::new(crate::unicode::WidthMethod::WcWidth).try_with_override('界', 5)?;
    let titled = box_node(
        "omitted-title",
        RenderableOptions {
            width: Some(8),
            height: Some(3),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            border_style: BoxBorderStyle::Single,
            title: Some("界界".to_owned()),
            ..Default::default()
        },
        Vec::new(),
    );
    let mut host = TerminalHost::try_with_limits(TerminalHostLimits {
        max_coordinate: 7,
        ..TerminalHostLimits::default()
    })?;
    host.replace_document_with_profile(document(vec![titled], Rgba::BLACK), profile)?;

    let mut buffer = OptimizedBuffer::new(8, 3);
    render(&host, &mut buffer);
    for x in 0..8 {
        assert_ne!(resolved_grapheme_at(&buffer, x, 0).as_deref(), Some("界"));
    }
    assert_eq!(resolved_grapheme_at(&buffer, 2, 0).as_deref(), Some("─"));
    Ok(())
}

#[test]
fn releases_managed_graphemes_on_complete_buffer_clear() -> Result<(), Box<dyn std::error::Error>> {
    // The slot-reuse check reads the process-wide grapheme pool, which every
    // test that draws a multi-codepoint cluster without a pool shares, so a
    // parallel test can take a slot this test has just freed. Run the
    // scenario in a child process that runs only this test, as
    // later_fills_drain_only_displaced_profiled_references_same_frame does.
    const CHILD: &str = "GENESIS_HOST_COMPLETE_CLEAR_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                test_path(
                    module_path!(),
                    "releases_managed_graphemes_on_complete_buffer_clear",
                )
                .as_str(),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while child.try_wait()?.is_none() {
            if std::time::Instant::now() >= deadline {
                let stopped = child.kill();
                let reaped = child.wait();
                stopped?;
                reaped?;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "isolated complete-clear test exceeded its deadline",
                )
                .into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let output = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "isolated complete-clear test failed: {stdout}"
        );
        assert!(stdout.contains("test result: ok. 1 passed;"), "{stdout}");
    } else {
        let clusters = [
            "a\u{301}", "a\u{302}", "a\u{303}", "a\u{304}", "a\u{305}", "a\u{306}", "a\u{307}",
            "a\u{308}",
        ];
        let mut host = TerminalHost::new();
        let mut buffer = OptimizedBuffer::new(4, 1);
        let mut global_pool_ids = HashSet::new();

        for (index, cluster) in clusters.iter().enumerate() {
            assert!(
                replace(
                    &mut host,
                    document(vec![text(format!("global-{index}"), *cluster)], Rgba::BLACK)
                )
                .is_ok()
            );
            render(&host, &mut buffer);
            match content_at(&buffer, 0, 0) {
                Some(CellContent::Grapheme(id)) => {
                    assert!(id.is_global());
                    global_pool_ids.insert(id.pool_id());
                }
                other => assert!(
                    matches!(other, Some(CellContent::Grapheme(_))),
                    "expected managed global grapheme, got {other:?}"
                ),
            }
        }
        assert!(
            global_pool_ids.len() <= 4,
            "distinct global slots were not being reused: {global_pool_ids:?}"
        );

        // Overwriting a global grapheme without a pool queues an orphan. The
        // next host clear must drain that queue before drawing the next frame.
        buffer.draw_text(0, 0, "X", Style::NONE);
        assert!(
            replace(
                &mut host,
                document(vec![text("orphan-next", "o\u{301}")], Rgba::BLACK)
            )
            .is_ok()
        );
        render(&host, &mut buffer);
        assert!(matches!(
            content_at(&buffer, 0, 0),
            Some(CellContent::Grapheme(id)) if id.is_global()
        ));

        assert!(host.clear().is_ok());
        render(&host, &mut buffer);
        assert_eq!(content_at(&buffer, 0, 0), Some(CellContent::Empty));

        let mut external_pool = GraphemePool::new();
        for cluster in clusters {
            buffer.draw_text_with_pool(&mut external_pool, 0, 0, cluster, Style::NONE);
            assert_eq!(external_pool.active_count(), 1);
            host.render_to_buffer(&mut buffer, &mut external_pool, 0.0);
            assert_eq!(external_pool.active_count(), 0);
        }
        assert_eq!(external_pool.total_slots(), 1);
        assert_eq!(external_pool.free_count(), 1);
    }
    Ok(())
}

#[test]
fn later_fills_drain_only_displaced_profiled_references_same_frame()
-> Result<(), Box<dyn std::error::Error>> {
    // The slot-reuse check reads the process-wide grapheme pool. Every test
    // that draws a multi-codepoint cluster without a pool interns into that
    // pool, so a parallel test can take a slot this test has just freed.
    // Run the scenario in a child process that runs only this test.
    const CHILD: &str = "GENESIS_HOST_DISPLACED_FILL_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                test_path(
                    module_path!(),
                    "later_fills_drain_only_displaced_profiled_references_same_frame",
                )
                .as_str(),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while child.try_wait()?.is_none() {
            if std::time::Instant::now() >= deadline {
                let stopped = child.kill();
                let reaped = child.wait();
                stopped?;
                reaped?;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "isolated displaced-fill test exceeded its deadline",
                )
                .into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let output = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "isolated displaced-fill test failed: {stdout}"
        );
        assert!(stdout.contains("test result: ok. 1 passed;"), "{stdout}");
    } else {
        let profile = WidthProfile::new(crate::unicode::WidthMethod::WcWidth);
        let fill_document = |id: String, cluster: &str, fill: Rgba| {
            document(
                vec![
                    text(id, cluster),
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
            "a\u{301}\u{302}",
            "b\u{301}\u{302}",
            "c\u{301}\u{302}",
            "d\u{301}\u{302}",
            "e\u{301}\u{302}",
            "f\u{301}\u{302}",
            "g\u{301}\u{302}",
            "h\u{301}\u{302}",
        ];
        let mut host = TerminalHost::new();
        let mut buffer = OptimizedBuffer::new(2, 1);
        let mut owner_pool = GraphemePool::new();
        let mut slots = HashSet::new();
        for (index, cluster) in opaque_clusters.iter().enumerate() {
            host.replace_document_with_profile(
                fill_document(format!("opaque-{index}"), cluster, Rgba::RED),
                profile.clone(),
            )?;
            host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
            assert_eq!(content_at(&buffer, 0, 0), Some(CellContent::Empty));
            let probe = crate::grapheme_pool::try_intern_default_with_width(cluster, 1)
                .ok_or_else(|| std::io::Error::other("global probe allocation failed"))?;
            assert_eq!(
                crate::grapheme_pool::managed_refcount(&owner_pool, probe),
                1
            );
            slots.insert(probe.pool_id());
            crate::grapheme_pool::decref_global(probe);
        }
        assert!(
            slots.len() <= 4,
            "displaced global slots were not reused: {slots:?}"
        );

        let retained = "z\u{301}\u{302}";
        host.replace_document_with_profile(
            fill_document(
                "translucent".to_owned(),
                retained,
                Rgba::new(0.0, 0.0, 1.0, 0.5),
            ),
            profile.clone(),
        )?;
        host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
        let Some(CellContent::Grapheme(retained_id)) = content_at(&buffer, 0, 0) else {
            return Err(std::io::Error::other("translucent fill displaced profiled text").into());
        };
        assert_eq!(
            crate::grapheme_pool::managed_refcount(&owner_pool, retained_id),
            1
        );
        host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
        let Some(CellContent::Grapheme(repeated_id)) = content_at(&buffer, 0, 0) else {
            return Err(std::io::Error::other("repeated translucent fill displaced text").into());
        };
        assert_eq!(
            crate::grapheme_pool::managed_refcount(&owner_pool, repeated_id),
            1
        );

        host.replace_document_with_profile(
            fill_document("opaque-final".to_owned(), retained, Rgba::GREEN),
            profile,
        )?;
        host.render_to_buffer(&mut buffer, &mut owner_pool, 0.0);
        assert_eq!(content_at(&buffer, 0, 0), Some(CellContent::Empty));
        let probe = crate::grapheme_pool::try_intern_default_with_width(retained, 1)
            .ok_or_else(|| std::io::Error::other("global probe allocation failed"))?;
        let probe_refcount = crate::grapheme_pool::managed_refcount(&owner_pool, probe);
        crate::grapheme_pool::decref_global(probe);
        assert_eq!(probe_refcount, 1);
    }
    Ok(())
}
