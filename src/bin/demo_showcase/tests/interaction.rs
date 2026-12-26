use super::super::runtime::dropped_log_count;
use super::super::*;

type InteractionTestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn test_action_quit() {
    let mut app = App::default();
    assert!(!app.should_quit);
    assert_eq!(app.mode, AppMode::Normal);
    assert_eq!(app.exit_reason, ExitReason::UserQuit);

    app.apply_action(&Action::ToggleHelp);
    assert_eq!(app.mode, AppMode::Help);
    assert!(!app.should_quit);

    app.apply_action(&Action::Quit);
    assert!(app.should_quit);
    assert_eq!(app.exit_reason, ExitReason::UserQuit);
    assert_eq!(app.mode, AppMode::Help);
}

// ========================================================================
// Easing Function Tests
// ========================================================================

#[test]
fn test_smoothstep_boundaries() {
    assert!((easing::smoothstep(0.0) - 0.0).abs() < f32::EPSILON);
    assert!((easing::smoothstep(1.0) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_smoothstep_midpoint() {
    // At t=0.5, smoothstep should return 0.5
    assert!((easing::smoothstep(0.5) - 0.5).abs() < 0.001);
}

#[test]
fn test_smoothstep_clamping() {
    // Values outside [0, 1] should be clamped
    assert!((easing::smoothstep(-0.5) - 0.0).abs() < f32::EPSILON);
    assert!((easing::smoothstep(1.5) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_ease_in_out_cubic_boundaries() {
    assert!((easing::ease_in_out_cubic(0.0) - 0.0).abs() < f32::EPSILON);
    assert!((easing::ease_in_out_cubic(1.0) - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_ease_in_out_cubic_midpoint() {
    // At t=0.5, ease_in_out_cubic should return 0.5
    assert!((easing::ease_in_out_cubic(0.5) - 0.5).abs() < 0.001);
}

#[test]
fn test_ease_out_cubic_boundaries() {
    assert!((easing::ease_out_cubic(0.0) - 0.0).abs() < f32::EPSILON);
    assert!((easing::ease_out_cubic(1.0) - 1.0).abs() < f32::EPSILON);
}

#[test]
#[allow(clippy::cast_precision_loss)] // Acceptable for test loop counter
fn test_pulse_range() {
    // Pulse should oscillate between 0 and 1
    let omega = std::f32::consts::TAU; // One cycle per second
    for i in 0..10 {
        let t = i as f32 * 0.1;
        let v = easing::pulse(t, omega);
        assert!(
            (0.0..=1.0).contains(&v),
            "pulse({t}, {omega}) = {v} out of range"
        );
    }
}

#[test]
fn test_pulse_at_zero() {
    // At t=0, pulse should be 0.5 + 0.5*sin(0) = 0.5
    assert!((easing::pulse(0.0, 1.0) - 0.5).abs() < f32::EPSILON);
}

// ========================================================================
// Animation Clock Tests
// ========================================================================

#[test]
fn test_animation_clock_new() {
    let clock = AnimationClock::new();
    assert!((clock.t - 0.0).abs() < f32::EPSILON);
    assert!((clock.dt - 0.0).abs() < f32::EPSILON);
    assert!(!clock.is_paused());
}

#[test]
fn test_animation_clock_tick_advances_time() {
    let mut clock = AnimationClock::new();
    let t0 = clock.t;
    clock.tick(false);
    let t1 = clock.t;
    let dt1 = clock.dt;
    assert!(!clock.is_paused());
    assert!(
        (AnimationClock::MIN_DT..=AnimationClock::MAX_DT).contains(&dt1),
        "dt should be within [MIN_DT, MAX_DT], got {dt1}"
    );
    assert!((t1 - dt1).abs() < f32::EPSILON);
    assert_ne!(t1, t0, "t should advance when not paused");

    clock.tick(false);
    assert!((clock.t - (t1 + clock.dt)).abs() < 1e-6);
    assert_ne!(clock.t, t1, "second tick should advance t further");
}

#[test]
fn test_animation_clock_paused_no_advance() {
    let mut clock = AnimationClock::new();
    clock.tick(true); // Paused
    assert!(clock.is_paused());
    assert!(
        (AnimationClock::MIN_DT..=AnimationClock::MAX_DT).contains(&clock.dt),
        "dt should still be computed when paused"
    );
    assert!(
        (clock.t - 0.0).abs() < f32::EPSILON,
        "t should not advance when paused"
    );

    // Resuming advances animation time by the computed dt.
    clock.tick(false);
    assert!(!clock.is_paused());
    assert!((clock.t - clock.dt).abs() < f32::EPSILON);
    assert_ne!(clock.t, 0.0);
}

#[test]
fn test_animation_clock_dt_clamped() {
    let mut clock = AnimationClock::new();
    let t0 = clock.t;
    clock.tick(false);
    assert!(
        clock.dt <= AnimationClock::MAX_DT,
        "dt should be clamped to MAX_DT"
    );
    assert!(
        clock.dt >= AnimationClock::MIN_DT,
        "dt should be at least MIN_DT"
    );
    assert!((clock.t - clock.dt).abs() < f32::EPSILON);
    assert_ne!(clock.t, t0);
}

#[test]
fn test_animation_clock_pulse_helper() {
    let clock = AnimationClock::new();
    let omega = std::f32::consts::TAU;
    let p = clock.pulse(omega);
    // At t=0, pulse should be 0.5
    assert!((p - 0.5).abs() < f32::EPSILON);
}

#[test]
fn test_animation_clock_t_offset() {
    let clock = AnimationClock::new();
    let offset = clock.t_offset(1.0);
    assert!((offset - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_overlay_anim_with_dt() {
    let mut anim = OverlayAnim::opening();
    assert!((anim.progress - 0.0).abs() < f32::EPSILON);

    // Tick with a fixed dt
    let dt = 0.05; // 50ms
    anim.tick(dt);
    // Progress should increase by SPEED * dt = 9.0 * 0.05 = 0.45
    assert!((anim.progress - 0.45).abs() < 0.001);

    // Tick again to complete
    anim.tick(0.1);
    assert!((anim.progress - 1.0).abs() < f32::EPSILON);
    assert!(anim.is_open());
}

#[test]
fn test_overlay_anim_closing_with_dt() {
    let mut anim = OverlayAnim::opening();
    anim.progress = 1.0; // Fully open
    anim.start_close();

    // Tick with dt
    anim.tick(0.05);
    // Progress should decrease by SPEED * dt = 9.0 * 0.05 = 0.45
    assert!((anim.progress - 0.55).abs() < 0.001);
}

// ========================================================================
// Content Wiring Tests
// ========================================================================

#[test]
fn test_demo_content_default() {
    let content = content::DemoContent::default();
    assert!(!content.files.is_empty(), "Should have default files");
    assert_eq!(content.files[0].name, "cache.rs");
    assert_eq!(content.files[0].language, content::Language::Rust);
    assert!(!content.seed_logs.is_empty(), "Should have seed logs");
    assert_eq!(content.metric_params.target_fps, 60);
}

#[test]
fn test_demo_content_primary_file() -> InteractionTestResult {
    let content = content::DemoContent::default();
    let primary = content.primary_file().ok_or("missing primary file")?;
    assert_eq!(primary.name, "cache.rs");
    assert_eq!(primary.language, content::Language::Rust);
    Ok(())
}

#[test]
fn test_demo_content_compute_metrics() {
    let content = content::DemoContent::default();
    let m0 = content.compute_metrics(0);
    let m1 = content.compute_metrics(1);
    assert_eq!(m0.fps, 60);
    assert!((m0.frame_time_ms - 1000.0 / 60.0).abs() < 0.01);
    assert_eq!(m0.cpu_percent, 15);
    assert_eq!(m0.memory_bytes, 50_000_000);
    assert_ne!(m0.memory_bytes, m1.memory_bytes);
}

#[test]
fn test_language_extension() {
    assert_eq!(content::Language::Rust.extension(), "rs");
    assert_eq!(content::Language::Markdown.extension(), "md");
    assert_eq!(content::Language::Plain.extension(), "txt");
}

#[test]
fn test_app_content_initialization() {
    let app = App::default();
    // App should start with content from DemoContent
    assert_eq!(app.current_file_idx, 0);
    assert!(!app.logs.is_empty(), "Should have seed logs");
    assert_eq!(app.target_fps, 60);
}

#[test]
fn test_app_current_file() -> InteractionTestResult {
    let app = App::default();
    let file = app.current_file().ok_or("missing current file")?;
    assert_eq!(file.name, "cache.rs");
    assert_eq!(file.language, content::Language::Rust);
    Ok(())
}

#[test]
fn test_app_current_file_name() {
    let app = App::default();
    assert_eq!(app.current_file_name(), "cache.rs");
}

#[test]
fn test_app_current_file_language() {
    let app = App::default();
    assert_eq!(app.current_file_language(), content::Language::Rust);
}

#[test]
fn test_app_next_file() {
    let mut app = App::default();
    assert_eq!(app.current_file_idx, 0);
    app.next_file();
    assert_eq!(app.current_file_idx, 1);
    assert_eq!(app.current_file_name(), "README.md");
    app.next_file();
    assert_eq!(app.current_file_idx, 2);
    assert_eq!(app.current_file_name(), "cache.py");
    app.next_file();
    assert_eq!(app.current_file_idx, 3);
    assert_eq!(app.current_file_name(), "Cargo.toml");
    // Wrap around
    app.next_file();
    assert_eq!(app.current_file_idx, 0);
    assert_eq!(app.current_file_name(), "cache.rs");
}

#[test]
fn test_app_prev_file() {
    let mut app = App::default();
    assert_eq!(app.current_file_idx, 0);
    // Wrap to last (now 4 files)
    app.prev_file();
    assert_eq!(app.current_file_idx, 3);
    assert_eq!(app.current_file_name(), "Cargo.toml");
    app.prev_file();
    assert_eq!(app.current_file_idx, 2);
    assert_eq!(app.current_file_name(), "cache.py");
    app.prev_file();
    assert_eq!(app.current_file_idx, 1);
    assert_eq!(app.current_file_name(), "README.md");
    app.prev_file();
    assert_eq!(app.current_file_idx, 0);
    assert_eq!(app.current_file_name(), "cache.rs");
}

#[test]
fn test_app_metrics_update() {
    let mut app = App::default();
    let initial_metrics = app.metrics;
    app.tick();
    // After tick, frame_count is 1, so metrics should be recomputed
    assert_eq!(app.frame_count, 1);
    // Metrics values change with frame count
    assert!(
        app.metrics.memory_bytes != initial_metrics.memory_bytes
            || app.metrics.cells_changed != initial_metrics.cells_changed
    );
}

#[test]
fn test_app_add_log() -> InteractionTestResult {
    let mut app = App::default();
    let initial_count = app.logs.len();
    app.add_log(content::LogEntry::new_static(
        "23:00:00",
        content::LogLevel::Info,
        "test",
        "Test log entry",
        None,
    ));
    assert_eq!(app.logs.len(), initial_count + 1);
    let added = app.logs.back().ok_or("missing added log entry")?;
    assert_eq!(added.timestamp.as_ref(), "23:00:00");
    assert_eq!(added.level, content::LogLevel::Info);
    assert_eq!(added.subsystem.as_ref(), "test");
    assert_eq!(added.message.as_ref(), "Test log entry");
    assert_eq!(added.link, None);
    Ok(())
}

// ========================================================================
// Bounded Log VecDeque Tests
// ========================================================================

#[test]
fn test_add_log_under_limit() {
    // When logs.len() < MAX_LOGS, no eviction should occur
    let mut app = App::default();
    app.logs.clear();

    // Add a few logs
    for i in 0..10 {
        app.add_log(content::LogEntry::new_runtime(
            format!("00:00:{i:02}"),
            content::LogLevel::Info,
            "test".to_string(),
            format!("Log entry {i}"),
        ));
    }

    // All logs should be retained
    assert_eq!(app.logs.len(), 10);
}

#[test]
fn test_add_log_at_limit_evicts_oldest() -> InteractionTestResult {
    let mut app = App::default();
    app.logs.clear();

    // Fill to capacity
    for i in 0..App::MAX_LOGS {
        app.add_log(content::LogEntry::new_runtime(
            format!("{i:06}"),
            content::LogLevel::Info,
            "test".to_string(),
            format!("Log {i}"),
        ));
    }
    assert_eq!(app.logs.len(), App::MAX_LOGS);

    // The first entry should have timestamp "000000"
    let first = app.logs.front().ok_or("missing front log")?;
    assert_eq!(first.timestamp.as_ref(), "000000");

    // Add one more
    app.add_log(content::LogEntry::new_runtime(
        "NEW".to_string(),
        content::LogLevel::Info,
        "test".to_string(),
        "Newest entry".to_string(),
    ));

    // Should still be at MAX_LOGS
    assert_eq!(app.logs.len(), App::MAX_LOGS);

    // Oldest entry should have been evicted
    let front_after = app.logs.front().ok_or("missing front log after eviction")?;
    assert_ne!(front_after.timestamp.as_ref(), "000000");
    // Should now start at "000001"
    assert_eq!(front_after.timestamp.as_ref(), "000001");

    // Newest entry should be at the back
    let back_after = app.logs.back().ok_or("missing back log after eviction")?;
    assert_eq!(back_after.timestamp.as_ref(), "NEW");
    Ok(())
}

#[test]
fn test_add_log_preserves_order() {
    let mut app = App::default();
    app.logs.clear();

    // Add logs in order
    for i in 0..5 {
        app.add_log(content::LogEntry::new_runtime(
            format!("{i}"),
            content::LogLevel::Info,
            "test".to_string(),
            format!("Message {i}"),
        ));
    }

    // Verify FIFO order: first in = front, last in = back
    let timestamps: Vec<&str> = app.logs.iter().map(|e| e.timestamp.as_ref()).collect();
    assert_eq!(timestamps, vec!["0", "1", "2", "3", "4"]);
}

#[test]
fn test_add_log_overflow_behavior() -> InteractionTestResult {
    let mut app = App::default();
    app.logs.clear();

    // Fill to capacity plus 5
    let total = App::MAX_LOGS + 5;
    for i in 0..total {
        app.add_log(content::LogEntry::new_runtime(
            format!("{i:06}"),
            content::LogLevel::Info,
            "test".to_string(),
            format!("Log {i}"),
        ));
    }

    // Should be capped at MAX_LOGS
    assert_eq!(app.logs.len(), App::MAX_LOGS);

    // First 5 entries should have been evicted
    // Oldest should now be "000005"
    let oldest = app.logs.front().ok_or("missing oldest log")?;
    assert_eq!(oldest.timestamp.as_ref(), "000005");

    // Newest should be the last one added
    let last = total - 1;
    let newest = app.logs.back().ok_or("missing newest log")?;
    assert_eq!(newest.timestamp.as_ref(), format!("{last:06}"));
    Ok(())
}

#[test]
fn test_dropped_log_count_increments() {
    // Reset the counter first
    let _ = dropped_log_count().swap(0, std::sync::atomic::Ordering::Relaxed);

    // Increment multiple times
    dropped_log_count().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    dropped_log_count().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    dropped_log_count().fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    // Check that it accumulated
    let count = dropped_log_count().load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(count, 3);

    // Clean up
    let _ = dropped_log_count().swap(0, std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn test_dropped_counter_swaps_zero() {
    // Reset the counter first
    let _ = dropped_log_count().swap(0, std::sync::atomic::Ordering::Relaxed);

    // Increment to 5
    for _ in 0..5 {
        dropped_log_count().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    // Swap with 0 should return 5 and reset to 0
    let dropped = dropped_log_count().swap(0, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(dropped, 5);

    // Counter should now be 0
    let after = dropped_log_count().load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(after, 0);
}

#[test]
fn test_metrics_compute_deterministic() {
    // Same frame + fps should produce same metrics
    let m1 = content::Metrics::compute(100, 60);
    let m2 = content::Metrics::compute(100, 60);
    assert_eq!(m1.fps, m2.fps);
    assert_eq!(m1.cpu_percent, m2.cpu_percent);
    assert_eq!(m1.memory_bytes, m2.memory_bytes);
    assert!((m1.pulse - m2.pulse).abs() < f32::EPSILON);
}

#[test]
fn test_metrics_memory_display() {
    let m = content::Metrics {
        memory_bytes: 50_000_000,
        ..Default::default()
    };
    assert_eq!(m.memory_display(), "50.0MB");

    let m2 = content::Metrics {
        memory_bytes: 500_000,
        ..Default::default()
    };
    assert_eq!(m2.memory_display(), "500.0KB");

    let m3 = content::Metrics {
        memory_bytes: 500,
        ..Default::default()
    };
    assert_eq!(m3.memory_display(), "500B");
}

// ========================================================================
// Palette Scroll Offset Tests
// ========================================================================

/// Helper to calculate scroll offset for palette list.
/// This mirrors the logic in `draw_palette_overlay()`.
fn calculate_scroll_offset(selected: usize, max_visible: usize) -> usize {
    if selected >= max_visible {
        selected - max_visible + 1
    } else {
        0
    }
}

/// Helper to check if an item at display index is selected.
/// This mirrors the logic in `draw_palette_overlay()`.
fn is_item_selected(display_index: usize, scroll_offset: usize, selected: usize) -> bool {
    (display_index + scroll_offset) == selected
}

#[test]
fn test_scroll_offset_zero_when_selected_visible() {
    // When selected item is within the visible range, offset should be 0
    assert_eq!(calculate_scroll_offset(0, 5), 0);
    assert_eq!(calculate_scroll_offset(1, 5), 0);
    assert_eq!(calculate_scroll_offset(2, 5), 0);
    assert_eq!(calculate_scroll_offset(3, 5), 0);
    assert_eq!(calculate_scroll_offset(4, 5), 0);
}

#[test]
fn test_scroll_offset_scrolls_to_selected() {
    // When selected >= max_visible, offset = selected - max_visible + 1
    assert_eq!(calculate_scroll_offset(5, 5), 1); // selected=5, max=5 -> offset=1
    assert_eq!(calculate_scroll_offset(6, 5), 2); // selected=6, max=5 -> offset=2
    assert_eq!(calculate_scroll_offset(10, 5), 6); // selected=10, max=5 -> offset=6
}

#[test]
fn test_scroll_offset_at_list_end() {
    // When selected is at the end of a longer list
    let list_len = 20;
    let max_visible = 5;

    // Last item selected
    let selected = list_len - 1; // 19
    let offset = calculate_scroll_offset(selected, max_visible);
    assert_eq!(offset, 15); // 19 - 5 + 1 = 15

    // The visible range would be items 15..20 (indices 15, 16, 17, 18, 19)
    // Item 19 should be at display position 4 (0-indexed)
    assert!(is_item_selected(4, offset, selected));
}

#[test]
fn test_is_selected_uses_actual_index() {
    // Verify the selection logic works correctly with scroll offset
    let selected = 7;
    let max_visible = 5;
    let offset = calculate_scroll_offset(selected, max_visible); // offset = 3

    // Display positions 0..5 map to actual indices 3..8
    assert!(!is_item_selected(0, offset, selected)); // 0+3=3 != 7
    assert!(!is_item_selected(1, offset, selected)); // 1+3=4 != 7
    assert!(!is_item_selected(2, offset, selected)); // 2+3=5 != 7
    assert!(!is_item_selected(3, offset, selected)); // 3+3=6 != 7
    assert!(is_item_selected(4, offset, selected)); // 4+3=7 == 7 ✓
}

#[test]
fn test_scroll_handles_single_item() {
    // When filtered list has only 1 item, max_visible = 1
    let offset = calculate_scroll_offset(0, 1);
    assert_eq!(offset, 0);

    // The single item should be selected at display position 0
    assert!(is_item_selected(0, offset, 0));
}

#[test]
fn test_scroll_handles_max_visible_equals_list_len() {
    // When max_visible equals or exceeds list length, no scrolling needed
    let list_len = 5;
    let max_visible = 5;

    // All positions should have offset 0
    for selected in 0..list_len {
        assert_eq!(calculate_scroll_offset(selected, max_visible), 0);
    }
}

#[test]
fn test_scroll_handles_large_list() {
    // Stress test with larger numbers
    let max_visible = 10;

    // Selected at position 50
    let offset = calculate_scroll_offset(50, max_visible);
    assert_eq!(offset, 41); // 50 - 10 + 1 = 41

    // Selected at position 100
    let offset = calculate_scroll_offset(100, max_visible);
    assert_eq!(offset, 91); // 100 - 10 + 1 = 91
}

#[test]
fn test_palette_state_filter_updates() {
    let mut state = PaletteState::default();

    // Initially all commands visible
    state.update_filter();
    assert_eq!(state.filtered.len(), PaletteState::COMMANDS.len());

    // Filter to "Toggle" - should match "Toggle Help", "Toggle Tour", "Toggle Debug"
    state.query = "Toggle".to_string();
    state.update_filter();
    assert!(state.filtered.len() >= 2); // At least 2 toggle commands

    // Filter to "Quit" - should match only one
    state.query = "Quit".to_string();
    state.update_filter();
    assert!(!state.filtered.is_empty(), "expected a non-empty value");
}

#[test]
fn test_palette_state_navigation() {
    let mut state = PaletteState::default();
    state.update_filter();

    // Start at 0
    assert_eq!(state.selected, 0);

    // Select down
    state.select_next();
    assert_eq!(state.selected, 1);

    // Select up
    state.select_prev();
    assert_eq!(state.selected, 0);

    // Select up at 0 should stay at 0 (saturating_sub)
    state.select_prev();
    assert_eq!(state.selected, 0);

    // Go to last item
    let last_idx = state.filtered.len() - 1;
    for _ in 0..last_idx {
        state.select_next();
    }
    assert_eq!(state.selected, last_idx);

    // Select down at end should stay at end
    state.select_next();
    assert_eq!(state.selected, last_idx);
}

// ========================================================================
// Metrics Compute Wraparound Tests
// ========================================================================

#[test]
fn test_frame_modulo_prevents_overflow() {
    // FRAME_CYCLE = 10_000_000
    // frame % FRAME_CYCLE should always stay bounded
    const FRAME_CYCLE: u64 = 10_000_000;

    // Test at various large frame counts
    for frame in [
        0,
        1,
        FRAME_CYCLE - 1,
        FRAME_CYCLE,
        FRAME_CYCLE + 1,
        u64::MAX,
    ] {
        let m = content::Metrics::compute(frame, 60);
        // Should not panic and produce valid results
        assert!(m.fps >= 1, "FPS should be >= 1 at frame {frame}");
        assert!(m.fps <= 120, "FPS should be <= 120 at frame {frame}");
    }
}

#[test]
fn test_fps_variation_bounded() {
    // The sine-based variation should keep fps in [1, 120]
    // Test across a full sine cycle
    for frame in 0..1000 {
        let m = content::Metrics::compute(frame, 60);
        assert!(
            m.fps >= 1 && m.fps <= 120,
            "FPS {} out of bounds at frame {}",
            m.fps,
            frame
        );
    }
}

#[test]
fn test_fps_clamp_prevents_negative() {
    // Even with low target FPS and negative sine phase, result clamps to 1.
    let m1 = content::Metrics::compute(0, 1);
    assert_eq!(m1.fps, 1, "FPS should clamp to 1 at target_fps=1");
    assert!((m1.frame_time_ms - 1000.0).abs() < 0.01);

    let m_neg = content::Metrics::compute(47, 1);
    assert_eq!(m_neg.fps, 1, "negative sine variation must clamp to 1");
    assert!((m_neg.frame_time_ms - 1000.0).abs() < 0.01);

    // Test with minimum possible target_fps: target_fps.max(1) floors at 1.
    let m0 = content::Metrics::compute(0, 0);
    assert_eq!(m0.fps, 1, "FPS should be 1 even with target_fps=0");
    assert!((m0.frame_time_ms - 1000.0).abs() < 0.01);

    let m60 = content::Metrics::compute(0, 60);
    assert_eq!(m60.fps, 60);
    assert_ne!(m0.fps, m60.fps);
}

#[test]
fn test_frame_time_no_div_by_zero() {
    // fps.max(1.0) should prevent division by zero
    for target_fps in [0, 1, 30, 60, 120] {
        for frame in [0, 1, 100, 1000] {
            let m = content::Metrics::compute(frame, target_fps);
            assert!(
                m.frame_time_ms.is_finite(),
                "frame_time_ms should be finite at frame={frame}, target_fps={target_fps}"
            );
            assert!(
                m.frame_time_ms > 0.0,
                "frame_time_ms should be positive at frame={frame}, target_fps={target_fps}"
            );
        }
    }
}

#[test]
fn test_cast_after_clamp() {
    // Ensure u32 cast happens after clamping (no undefined behavior)
    // The dangerous case would be a negative float cast to u32
    // Test with frame values that push sine to negative territory
    for frame in 0..200 {
        let m = content::Metrics::compute(frame, 60);
        // u32 cast should have succeeded without UB
        assert!(m.fps >= 1);
        assert!(m.fps <= 120);
        assert!(m.cpu_percent <= 100);
    }
}

#[test]
fn test_metrics_at_frame_zero() {
    let m = content::Metrics::compute(0, 60);

    // At frame 0:
    // fps_variation = sin(0) * 2.0 = 0.0, so fps should be ~60
    assert_eq!(m.fps, 60);

    // frame_time_ms = 1000.0 / 60.0
    assert!((m.frame_time_ms - 1000.0 / 60.0).abs() < 0.01);

    // cpu: sin(0)*10 + 15 = 15
    assert_eq!(m.cpu_percent, 15);

    // memory: 50_000_000 + (0 * 10_000) = 50_000_000
    assert_eq!(m.memory_bytes, 50_000_000);

    // pulse at frame 0: sin(0) = 0.0
    assert!((m.pulse - 0.0).abs() < 0.01);

    // cells_changed at frame 0: 1920 (full screen)
    assert_eq!(m.cells_changed, 1920);

    // bytes_written: 1920 * 8 + 100 = 15460
    assert_eq!(m.bytes_written, 1920 * 8 + 100);
}

// ========================================================================
// Interactive Resize Signal Tests
// ========================================================================

#[test]
fn test_interactive_resize_skips_unchanged_without_signal_and_repaints_with_signal()
-> InteractionTestResult {
    let mut renderer = Renderer::new_unmanaged_with_writer(80, 24, Box::new(io::sink()))?;
    let mut app = App::default();
    let mut last_handled_raw_size = (80, 24);

    // First present establishes the initial frame; second identical frame diffs to zero.
    renderer.clear();
    renderer
        .buffer()
        .draw_text(0, 0, "steady", Style::default());
    renderer.present()?;
    assert_eq!(renderer.stats().last_frame_cells, 80 * 24);

    renderer
        .buffer()
        .draw_text(0, 0, "steady", Style::default());
    renderer.present()?;
    assert_eq!(renderer.stats().last_frame_cells, 0);
    assert_eq!(renderer.throughput_stats().last_frame_bytes, 0);

    // Negative control: same size without a resize signal skips resize and repaint.
    let skipped = interactive::apply_interactive_resize_with_signal(
        &mut renderer,
        &mut app,
        &mut last_handled_raw_size,
        80,
        24,
        false,
    );
    assert!(!skipped);
    assert_eq!(last_handled_raw_size, (80, 24));
    assert!(!app.force_redraw);
    assert_eq!(app.toasts.len(), 0);

    renderer
        .buffer()
        .draw_text(0, 0, "steady", Style::default());
    renderer.present()?;
    assert_eq!(
        renderer.stats().last_frame_cells,
        0,
        "unchanged poll without signal must not trigger a full repaint"
    );
    assert_eq!(renderer.throughput_stats().last_frame_bytes, 0);

    // Shrink-and-restore burst between polls: dimensions match, but signal arrived.
    app.overlays.open(Overlay::Help(HelpState {
        scroll: 5,
        ..HelpState::default()
    }));
    let repainted = interactive::apply_interactive_resize_with_signal(
        &mut renderer,
        &mut app,
        &mut last_handled_raw_size,
        80,
        24,
        true,
    );
    assert!(repainted);
    assert_eq!(last_handled_raw_size, (80, 24));
    assert!(app.force_redraw);
    assert_eq!(app.toasts.len(), 1);
    let toast = app.toasts.iter().next().ok_or("missing resize toast")?;
    assert_eq!(toast.title, "Resized to 80×24");
    let Some(Overlay::Help(help_state)) = &app.overlays.active else {
        return Err("expected Help overlay to remain active".into());
    };
    assert_eq!(
        help_state.scroll, 0,
        "app.handle_resize must reset Help overlay scroll"
    );

    // Even without calling renderer.invalidate(), renderer.resize() forced a full repaint.
    renderer.clear();
    renderer
        .buffer()
        .draw_text(0, 0, "steady", Style::default());
    renderer.present()?;
    assert_eq!(
        renderer.stats().last_frame_cells,
        80 * 24,
        "signaled same-size resize must repaint every cell"
    );
    assert!(renderer.throughput_stats().last_frame_bytes > 0);

    // Subsequent frame with no change and no signal returns to zero-cell diffing.
    renderer
        .buffer()
        .draw_text(0, 0, "steady", Style::default());
    renderer.present()?;
    assert_eq!(renderer.stats().last_frame_cells, 0);
    assert_eq!(renderer.throughput_stats().last_frame_bytes, 0);
    Ok(())
}

#[test]
fn test_interactive_resize_handles_polled_dimension_change() -> InteractionTestResult {
    let mut renderer = Renderer::new_unmanaged_with_writer(80, 24, Box::new(io::sink()))?;
    let mut app = App::default();
    let mut last_handled_raw_size = (80, 24);

    // A polled dimension change still resizes even when resize_signaled is false.
    let changed = interactive::apply_interactive_resize_with_signal(
        &mut renderer,
        &mut app,
        &mut last_handled_raw_size,
        60,
        20,
        false,
    );
    assert!(changed);
    assert_eq!(last_handled_raw_size, (60, 20));
    assert_eq!(renderer.size(), (60, 20));
    assert!(app.force_redraw);
    let toast = app.toasts.iter().next().ok_or("missing resize toast")?;
    assert_eq!(toast.title, "Resized to 60×20");

    // Negative control: calling again with the new unchanged size and no signal is a no-op.
    app.force_redraw = false;
    app.toasts.clear();
    let repeated = interactive::apply_interactive_resize_with_signal(
        &mut renderer,
        &mut app,
        &mut last_handled_raw_size,
        60,
        20,
        false,
    );
    assert!(!repeated);
    assert!(!app.force_redraw);
    assert_eq!(app.toasts.len(), 0);

    #[cfg(not(unix))]
    {
        let watcher = interactive::SigwinchWatcher::install();
        assert!(!watcher.take_pending());
    }

    // Wrapper apply_interactive_resize delegates the same unsignaled resize behavior.
    interactive::apply_interactive_resize(
        &mut renderer,
        &mut app,
        &mut last_handled_raw_size,
        72,
        22,
    );
    assert_eq!(last_handled_raw_size, (72, 22));
    assert_eq!(renderer.size(), (72, 22));
    assert!(app.force_redraw);
    Ok(())
}

#[cfg(unix)]
#[test]
fn test_sigwinch_watcher_consumes_signal_once_and_restores_disposition() {
    // SAFETY: `libc::sigaction` is a plain C struct; zero bytes are valid
    // before `libc::sigaction` populates it.
    let mut before: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: Passing a null `act` queries the current disposition without modifying it.
    let query_before_rc =
        unsafe { libc::sigaction(libc::SIGWINCH, std::ptr::null(), &raw mut before) };
    assert_eq!(
        query_before_rc, 0,
        "querying initial SIGWINCH disposition must succeed"
    );

    {
        let watcher = interactive::SigwinchWatcher::install();
        // Negative control: no SIGWINCH has been delivered yet.
        assert!(
            !watcher.take_pending(),
            "take_pending must return false before SIGWINCH arrives"
        );

        // SAFETY: SIGWINCH is non-fatal and handled by the installed watcher.
        let raise_rc = unsafe { libc::raise(libc::SIGWINCH) };
        assert_eq!(raise_rc, 0, "raising SIGWINCH must succeed");

        assert!(
            watcher.take_pending(),
            "first take_pending after SIGWINCH must return true"
        );
        assert!(
            !watcher.take_pending(),
            "second take_pending without another SIGWINCH must return false"
        );

        // A later SIGWINCH sets the flag again and is consumed once.
        // SAFETY: SIGWINCH is non-fatal and handled by the installed watcher.
        let second_raise_rc = unsafe { libc::raise(libc::SIGWINCH) };
        assert_eq!(second_raise_rc, 0, "second SIGWINCH raise must succeed");
        assert!(watcher.take_pending());
        assert!(!watcher.take_pending());
    }

    // SAFETY: `libc::sigaction` is a plain C struct populated by the query.
    let mut after: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: Passing a null `act` queries the restored disposition without modifying it.
    let query_after_rc =
        unsafe { libc::sigaction(libc::SIGWINCH, std::ptr::null(), &raw mut after) };
    assert_eq!(
        query_after_rc, 0,
        "querying restored SIGWINCH disposition must succeed"
    );
    assert_eq!(
        after.sa_sigaction, before.sa_sigaction,
        "dropping SigwinchWatcher must restore the previous SIGWINCH handler"
    );
}
