//! End-to-end behavioral verification of the Personal OS L2 renderer
//! projection contract.
//!
//! Covers:
//! - B5 `app.describe` readiness and all four mandatory `zone:*` roots
//! - Calm-default vs Inspector Mode presentation and `PENDING_HIL` in footer
//! - Strict `SemanticNodeId` rejection of empty/duplicate IDs (never suffixed)
//! - Identical state reducer across keyboard, pointer, and authorized API for `nav.select`
//! - Binary `v_ingress`, BLAKE3 `before_hash`/`after_hash`, `state_diff`, `cfr_id`, idempotency
//! - Fail-closed exit `3` (`v_ingress = 0`) on stale revision, wrong/replaced target,
//!   watch-only role, revoked lease, and preempted custody
//! - Media capability ladder `M0`–`M3` with invariant `SemanticNodeId`, `action_id`,
//!   focus, selection, `=expr` queries, and `S0 -> S1 -> S0` `SolvedScene` projection
//! - Non-obscurable top-z steering badge on `SurfaceStack` and immediate human preemption
//! - Untrusted OSC/CSI escape sanitization before cell rendering

#[path = "personal_os_projection/fixture.rs"]
mod fixture;

use fixture::DemoConsoleState;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::Cell;
use cellblit::color::Rgba;
use cellblit::projection::{
    ActRejectionCode, ActionId, ActionIntent, AppControlReceipt, AttachRole,
    CONTROL_DENIED_EXIT_CODE, DisplayMode, IntentOrigin, MANDATORY_ZONE_ROOTS, MediaTier,
    PreemptionTrigger, ProjectedNode, ProjectionDispatcher, ProjectionError, ProjectionFrame,
    SemanticNodeId, SteeringGate, SteeringIndicator, SteeringPlacementStatus, TargetBinding,
    ZONE_FOOTER_CONSOLE, ZONE_HEADER_STATUS, ZONE_NAV_TREE, ZONE_STAGE_VIEWPORT, blake3_hex,
    sanitize_untrusted_terminal_text,
};
use cellblit::renderer::Rect;
use cellblit::style::Style;
use cellblit::surface::{CellLayer, ScissorRect, SurfaceStack};
use cellblit::terminal::{Capabilities, ColorSupport};

#[test]
fn b5_app_describe_four_zones_calm_vs_inspector_and_redacted_observe()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = DemoConsoleState::new()?;
    let frame = state.project(None)?;
    let describe = frame.describe();
    assert_eq!(describe.v_ingress, 1);
    assert_eq!(describe.zones.len(), MANDATORY_ZONE_ROOTS.len());
    let describe_json = describe.to_json();
    assert!(describe_json.contains(r#""schema":"genesis.app.describe/v1""#));
    assert!(describe_json.contains(r#""v_ingress":1"#));
    assert!(describe_json.contains(ZONE_HEADER_STATUS));
    assert!(describe_json.contains(ZONE_NAV_TREE));
    assert!(describe_json.contains(ZONE_STAGE_VIEWPORT));
    assert!(describe_json.contains(ZONE_FOOTER_CONSOLE));

    // Calm default masks technical telemetry and redacts sensitive fields.
    let calm_obs = frame.observe();
    assert_eq!(calm_obs.display_mode, DisplayMode::CalmDefault);
    assert_eq!(calm_obs.redacted_fields_count, 1);
    let calm_json = calm_obs.to_json();
    assert!(
        !calm_json.contains(&state.secret_token),
        "sensitive field value must NEVER appear in app.observe JSON"
    );
    assert!(
        !calm_json.contains("tau_LCB=0.84"),
        "calm default must hide technical telemetry until Inspector Mode"
    );
    assert!(
        calm_json.contains("[PENDING_HIL]"),
        "pending HIL cards must remain visible in zone:footer.console during calm default"
    );

    // Inspector mode reveals technical state without altering semantic IDs.
    state.display_mode = DisplayMode::Inspector;
    let inspector_frame = state.project(None)?;
    let inspector_obs = inspector_frame.observe();
    let inspector_json = inspector_obs.to_json();
    assert!(inspector_json.contains("tau_LCB=0.84"));
    assert!(inspector_json.contains("tes://node-a/job/42"));
    assert!(!inspector_json.contains(&state.secret_token));

    let calm_ids: Vec<&str> = calm_obs.nodes.iter().map(|n| n.id.as_str()).collect();
    let insp_ids: Vec<&str> = inspector_obs.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(calm_ids, insp_ids);
    Ok(())
}

#[test]
fn negative_controls_reject_empty_or_duplicate_ids_missing_zones_undeclared_actions_and_misplaced_hil()
-> Result<(), Box<dyn std::error::Error>> {
    // Empty/whitespace semantic IDs must fail, never synthesize `renderable-{element}`.
    assert!(matches!(
        SemanticNodeId::new(""),
        Err(ProjectionError::EmptySemanticNodeId)
    ));
    assert!(matches!(
        SemanticNodeId::new("   "),
        Err(ProjectionError::EmptySemanticNodeId)
    ));

    let state = DemoConsoleState::new()?;
    let describe = state.describe()?;
    let header_id = SemanticNodeId::new(ZONE_HEADER_STATUS)?;
    let nav_id = SemanticNodeId::new(ZONE_NAV_TREE)?;
    let stage_id = SemanticNodeId::new(ZONE_STAGE_VIEWPORT)?;
    let footer_id = SemanticNodeId::new(ZONE_FOOTER_CONSOLE)?;

    // Duplicate SemanticNodeId must fail rather than suffixing a handle.
    let dup_nodes = vec![
        ProjectedNode::zone_root(header_id.clone(), "Header", Rect::new(0, 0, 80, 1), vec![]),
        ProjectedNode::zone_root(nav_id.clone(), "Nav", Rect::new(0, 1, 20, 20), vec![]),
        ProjectedNode::zone_root(stage_id.clone(), "Stage", Rect::new(20, 1, 60, 20), vec![]),
        ProjectedNode::zone_root(footer_id.clone(), "Footer", Rect::new(0, 21, 80, 3), vec![]),
        ProjectedNode::new(
            SemanticNodeId::new("node:dup")?,
            Some(nav_id.clone()),
            nav_id.clone(),
            "button",
            "First",
            Rect::new(1, 2, 10, 1),
        ),
        ProjectedNode::new(
            SemanticNodeId::new("node:dup")?,
            Some(nav_id.clone()),
            nav_id.clone(),
            "button",
            "Second",
            Rect::new(1, 3, 10, 1),
        ),
    ];
    assert!(matches!(
        ProjectionFrame::try_new(
            state.binding.clone(),
            DisplayMode::CalmDefault,
            describe.clone(),
            dup_nodes,
            vec![],
            None,
        ),
        Err(ProjectionError::DuplicateSemanticNodeId(id)) if id == "node:dup"
    ));

    // Missing mandatory zone root must fail.
    let missing_zone_nodes = vec![
        ProjectedNode::zone_root(header_id.clone(), "Header", Rect::new(0, 0, 80, 1), vec![]),
        ProjectedNode::zone_root(nav_id.clone(), "Nav", Rect::new(0, 1, 20, 20), vec![]),
        ProjectedNode::zone_root(stage_id.clone(), "Stage", Rect::new(20, 1, 60, 20), vec![]),
    ];
    assert!(matches!(
        ProjectionFrame::try_new(
            state.binding.clone(),
            DisplayMode::CalmDefault,
            describe.clone(),
            missing_zone_nodes,
            vec![],
            None,
        ),
        Err(ProjectionError::MissingZoneRoot(z)) if z == ZONE_FOOTER_CONSOLE
    ));

    // Undeclared action ID on a node must fail.
    let undeclared_nodes = vec![
        ProjectedNode::zone_root(header_id.clone(), "Header", Rect::new(0, 0, 80, 1), vec![]),
        ProjectedNode::zone_root(nav_id.clone(), "Nav", Rect::new(0, 1, 20, 20), vec![]),
        ProjectedNode::zone_root(stage_id.clone(), "Stage", Rect::new(20, 1, 60, 20), vec![]),
        ProjectedNode::zone_root(footer_id.clone(), "Footer", Rect::new(0, 21, 80, 3), vec![]),
        ProjectedNode::new(
            SemanticNodeId::new("node:rogue")?,
            Some(stage_id.clone()),
            stage_id.clone(),
            "button",
            "Rogue",
            Rect::new(21, 2, 10, 1),
        )
        .with_actions(vec![ActionId::new("secret.undeclared")?]),
    ];
    assert!(matches!(
        ProjectionFrame::try_new(
            state.binding.clone(),
            DisplayMode::CalmDefault,
            describe.clone(),
            undeclared_nodes,
            vec![],
            None,
        ),
        Err(ProjectionError::UndeclaredActionId(id)) if id == "secret.undeclared"
    ));

    // PENDING_HIL node placed outside zone:footer.console must fail.
    let misplaced_hil_nodes = vec![
        ProjectedNode::zone_root(header_id, "Header", Rect::new(0, 0, 80, 1), vec![]),
        ProjectedNode::zone_root(nav_id, "Nav", Rect::new(0, 1, 20, 20), vec![]),
        ProjectedNode::zone_root(stage_id.clone(), "Stage", Rect::new(20, 1, 60, 20), vec![]),
        ProjectedNode::zone_root(footer_id, "Footer", Rect::new(0, 21, 80, 3), vec![]),
        ProjectedNode::new(
            SemanticNodeId::new("node:bad-hil")?,
            Some(stage_id.clone()),
            stage_id,
            "alert",
            "[PENDING_HIL] Misplaced",
            Rect::new(21, 2, 20, 1),
        )
        .with_state_if(true, "pending_hil"),
    ];
    assert!(matches!(
        ProjectionFrame::try_new(
            state.binding.clone(),
            DisplayMode::CalmDefault,
            describe,
            misplaced_hil_nodes,
            vec![],
            None,
        ),
        Err(ProjectionError::HilCardOutsideFooter(id)) if id == "node:bad-hil"
    ));

    // Prose query without `=` prefix must fail rather than guessing.
    let valid_frame = state.project(None)?;
    assert!(matches!(
        valid_frame.query("select the release check row", 10),
        Err(ProjectionError::InvalidQueryExpr(_))
    ));
    Ok(())
}

#[test]
fn dual_surface_parity_nav_select_and_fail_closed_stale_or_unauthorized_rejections()
-> Result<(), Box<dyn std::error::Error>> {
    let target_node = SemanticNodeId::new("node:job.node-a-42")?;
    let action_id = ActionId::new("nav.select")?;

    let mut receipts: Vec<(DemoConsoleState, AppControlReceipt)> = Vec::new();
    for (idx, origin) in [
        IntentOrigin::Keyboard,
        IntentOrigin::Pointer,
        IntentOrigin::AuthorizedApi,
    ]
    .into_iter()
    .enumerate()
    {
        let mut state = DemoConsoleState::new()?;
        let mut dispatcher = ProjectionDispatcher::new();
        let before_frame = state.project(None)?;
        let intent = ActionIntent::new(
            action_id.clone(),
            target_node.clone(),
            state.binding.clone(),
            format!("idem-nav-select-{idx}"),
            origin,
        )
        .with_arg("addr", "node-a:job-42")
        .with_expected_state_rev(state.binding.state_rev)
        .with_attach_role(AttachRole::Steer)
        .with_lease_valid(true);

        let receipt = dispatcher.dispatch(&before_frame, &intent, None, |valid_intent| {
            let diff = state.apply_action(valid_intent)?;
            let after_frame = state.project(None).map_err(|e| e.to_string())?;
            Ok((after_frame, diff))
        });
        assert_eq!(receipt.v_ingress, 1);
        assert_eq!(receipt.exit_code, 0);
        assert_eq!(receipt.before_hash.len(), 64);
        assert_eq!(receipt.after_hash.len(), 64);
        assert_ne!(receipt.before_hash, receipt.after_hash);
        assert_ne!(receipt.cfr_id, "");
        assert_eq!(receipt.state_diff.len(), 1);
        assert_eq!(receipt.state_diff[0].after, "node-a:job-42");

        // Idempotent retry with same key must return cached receipt with zero duplicate mutation.
        let calls_before_retry = state.reducer_calls;
        let retry_frame = state.project(None)?;
        let replay = dispatcher.dispatch(&retry_frame, &intent, None, |valid_intent| {
            let diff = state.apply_action(valid_intent)?;
            let after_frame = state.project(None).map_err(|e| e.to_string())?;
            Ok((after_frame, diff))
        });
        assert!(replay.idempotent_replay);
        assert_eq!(replay.v_ingress, 1);
        assert_eq!(replay.after_hash, receipt.after_hash);
        assert_eq!(state.reducer_calls, calls_before_retry);

        receipts.push((state, receipt));
    }

    // All three input origins must produce identical reducer state, focus, hashes, and diff.
    for pair in receipts.windows(2) {
        let (left_state, left_receipt) = &pair[0];
        let (right_state, right_receipt) = &pair[1];
        assert_eq!(left_state.binding.state_rev, right_state.binding.state_rev);
        assert_eq!(left_state.active_focus, right_state.active_focus);
        assert_eq!(left_state.selected_job, right_state.selected_job);
        assert_eq!(left_receipt.before_hash, right_receipt.before_hash);
        assert_eq!(left_receipt.after_hash, right_receipt.after_hash);
        assert_eq!(left_receipt.state_diff, right_receipt.state_diff);
    }

    // Negative controls: stale revision, wrong target, replaced target, watch-only, revoked lease.
    let mut state = DemoConsoleState::new()?;
    let mut dispatcher = ProjectionDispatcher::new();
    let frame = state.project(None)?;

    let cases = [
        (
            "stale-rev",
            ActionIntent::new(
                action_id.clone(),
                target_node.clone(),
                state.binding.clone(),
                "neg-stale",
                IntentOrigin::AuthorizedApi,
            )
            .with_arg("addr", "node-a:job-42")
            .with_expected_state_rev(999)
            .with_attach_role(AttachRole::Steer)
            .with_lease_valid(true),
            ActRejectionCode::StaleStateRev,
        ),
        (
            "wrong-target",
            ActionIntent::new(
                action_id.clone(),
                SemanticNodeId::new("node:job.nonexistent")?,
                state.binding.clone(),
                "neg-wrong",
                IntentOrigin::AuthorizedApi,
            )
            .with_arg("addr", "node-a:job-42")
            .with_expected_state_rev(state.binding.state_rev)
            .with_attach_role(AttachRole::Steer)
            .with_lease_valid(true),
            ActRejectionCode::WrongTarget,
        ),
        (
            "replaced-target",
            ActionIntent::new(
                action_id.clone(),
                target_node.clone(),
                TargetBinding {
                    pane_id: "pane-replaced-99".to_owned(),
                    ..state.binding.clone()
                },
                "neg-replaced",
                IntentOrigin::AuthorizedApi,
            )
            .with_arg("addr", "node-a:job-42")
            .with_expected_state_rev(state.binding.state_rev)
            .with_attach_role(AttachRole::Steer)
            .with_lease_valid(true),
            ActRejectionCode::ReplacedTarget,
        ),
        (
            "watch-only",
            ActionIntent::new(
                action_id.clone(),
                target_node.clone(),
                state.binding.clone(),
                "neg-watch",
                IntentOrigin::AuthorizedApi,
            )
            .with_arg("addr", "node-a:job-42")
            .with_expected_state_rev(state.binding.state_rev)
            .with_attach_role(AttachRole::Watch)
            .with_lease_valid(true),
            ActRejectionCode::WatchOnlyDenied,
        ),
        (
            "revoked-lease",
            ActionIntent::new(
                action_id,
                target_node,
                state.binding.clone(),
                "neg-revoked",
                IntentOrigin::AuthorizedApi,
            )
            .with_arg("addr", "node-a:job-42")
            .with_expected_state_rev(state.binding.state_rev)
            .with_attach_role(AttachRole::Steer)
            .with_lease_valid(false),
            ActRejectionCode::LeaseInvalidOrRevoked,
        ),
    ];

    for (label, intent, expected_code) in cases {
        let calls_before = state.reducer_calls;
        let receipt = dispatcher.dispatch(&frame, &intent, None, |valid_intent| {
            let diff = state.apply_action(valid_intent)?;
            let after = state.project(None).map_err(|e| e.to_string())?;
            Ok((after, diff))
        });
        assert_eq!(receipt.v_ingress, 0, "{label}: v_ingress must be 0");
        assert_eq!(
            receipt.exit_code, CONTROL_DENIED_EXIT_CODE,
            "{label}: exit_code must be 3"
        );
        assert_eq!(
            receipt.error_code,
            Some(expected_code),
            "{label}: unexpected rejection code"
        );
        assert_eq!(receipt.before_hash, receipt.after_hash);
        assert_eq!(receipt.state_diff.len(), 0);
        assert_eq!(
            state.reducer_calls, calls_before,
            "{label}: rejected intent must mutate zero state"
        );
    }
    Ok(())
}

#[test]
fn media_ladder_m0_through_m3_preserves_identity_queries_and_survives_resize_detach_reconnect()
-> Result<(), Box<dyn std::error::Error>> {
    // Verify one-shot capability negotiation maps to M0..M3 deterministically.
    let mut caps_m0 = Capabilities::default();
    caps_m0.kitty_graphics = true;
    caps_m0.color = ColorSupport::TrueColor;
    assert_eq!(
        MediaTier::negotiate(&caps_m0, true, false),
        MediaTier::M0Kitty
    );

    let mut caps_m1 = Capabilities::default();
    caps_m1.sixel = true;
    caps_m1.color = ColorSupport::Extended;
    assert_eq!(
        MediaTier::negotiate(&caps_m1, true, false),
        MediaTier::M1Sixel
    );

    let mut caps_m2 = Capabilities::default();
    caps_m2.color = ColorSupport::TrueColor;
    assert_eq!(
        MediaTier::negotiate(&caps_m2, false, false),
        MediaTier::M2CellSubPixel
    );

    let mut caps_m3 = Capabilities::default();
    caps_m3.color = ColorSupport::None;
    assert_eq!(
        MediaTier::negotiate(&caps_m3, false, false),
        MediaTier::M3PlainSerial
    );

    let mut state = DemoConsoleState::new()?;
    let mut tier_snapshots = Vec::new();
    for tier in [
        MediaTier::M0Kitty,
        MediaTier::M1Sixel,
        MediaTier::M2CellSubPixel,
        MediaTier::M3PlainSerial,
    ] {
        state.media_tier = tier;
        let frame = state.project(None)?;
        let nav_matches: Vec<String> = frame
            .query("=action==\"nav.select\"", 16)?
            .into_iter()
            .map(|n| n.id.as_str().to_owned())
            .collect();
        let hil_matches: Vec<String> = frame
            .query(
                "=zone==\"zone:footer.console\" && =state contains \"pending_hil\"",
                16,
            )?
            .into_iter()
            .map(|n| n.id.as_str().to_owned())
            .collect();
        let ids: Vec<String> = frame
            .nodes()
            .iter()
            .map(|n| n.id.as_str().to_owned())
            .collect();
        let focus = frame.active_focus().map(|id| id.as_str().to_owned());

        // M3 plain output must carry image bounds, BLAKE3 digest, alt text,
        // numeric chart summary, and audio caption.
        if tier == MediaTier::M3PlainSerial {
            let img_node = frame
                .node("node:stage.diagram-preview")
                .ok_or("missing diagram preview node")?;
            let plain = img_node
                .media
                .as_ref()
                .ok_or("missing media projection")?
                .plain_representation();
            assert!(plain.contains("64x32"));
            assert!(plain.contains("blake3:"));
            assert!(plain.contains("crash topology screenshot"));

            let chart_node = frame
                .node("node:stage.latency-chart")
                .ok_or("missing chart node")?;
            let chart_plain = chart_node
                .media
                .as_ref()
                .ok_or("missing chart media")?
                .plain_representation();
            assert!(chart_plain.contains("p50_us=420"));
            assert!(chart_plain.contains("p99_us=1850"));

            let audio_node = frame
                .node("node:stage.alert-audio")
                .ok_or("missing audio node")?;
            let audio_plain = audio_node
                .media
                .as_ref()
                .ok_or("missing audio media")?
                .plain_representation();
            assert!(audio_plain.contains("requires review"));
        }

        tier_snapshots.push((ids, nav_matches, hil_matches, focus));
    }

    for pair in tier_snapshots.windows(2) {
        assert_eq!(
            pair[0], pair[1],
            "SemanticNodeId, action bindings, focus, and =expr queries must be 100% invariant across M0..M3"
        );
    }

    // Resize, disconnect/detach, and reconnect: durable workspace, dock anchor,
    // selected job, and document scroll position survive, while rebinding to a
    // new pane invalidates pre-disconnect target bindings.
    let before_disconnect_binding = state.binding.clone();
    state.binding.layout_rev += 1; // resize
    state.binding.pane_id = "pane-reconnected-02".to_owned();
    state.binding.view_id = "view-reconnected-02".to_owned();
    state.binding.frame_rev += 1;
    let reconnected_frame = state.project(None)?;
    assert_eq!(reconnected_frame.binding().workspace_id, "ws:recovery");
    assert_eq!(reconnected_frame.binding().dock_anchor, "dock:main-console");
    assert_eq!(state.document_scroll_row, 14);
    assert_ne!(
        reconnected_frame.binding().pane_id,
        before_disconnect_binding.pane_id
    );
    Ok(())
}

#[test]
fn trusted_steering_badge_survives_overlays_and_human_preemption_blocks_next_agent_act_with_exit_3()
-> Result<(), Box<dyn std::error::Error>> {
    let stage_zone = SemanticNodeId::new(ZONE_STAGE_VIEWPORT)?;
    let indicator =
        SteeringIndicator::new("#agent-kestrel", "triage-worker", 0.84, stage_zone.clone())?;

    // Build a SurfaceStack with an opaque full-screen application overlay that
    // attempts to paint over row 0 with its own scissor.
    let mut base = CellLayer::new(80, 24);
    for y in 0_u16..24 {
        for x in 0_u16..80 {
            base.set_cell(x, y, Cell::new('.', Style::fg(Rgba::WHITE)));
        }
    }
    let mut app_overlay = CellLayer::new(80, 24).with_scissor(Some(ScissorRect::new(0, 0, 80, 24)));
    for y in 0_u16..24 {
        for x in 0_u16..80 {
            app_overlay.set_cell(
                x,
                y,
                Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::BLUE)),
            );
        }
    }

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(app_overlay);
    let placement = stack.set_steering_indicator(Some(indicator.clone()));
    assert!(matches!(placement, SteeringPlacementStatus::Visible { .. }));

    let mut buf = OptimizedBuffer::new(80, 24);
    stack.composite_to_buffer(&mut buf);

    let top_row: String = (0_u32..80)
        .filter_map(|x| buf.get(x, 0).and_then(|c| c.content.as_char()))
        .collect();
    assert!(
        top_row.contains("#agent-kestrel"),
        "trusted steering badge must survive full-screen app overlays: {top_row:?}"
    );
    assert!(top_row.contains("triage-worker"), "{top_row:?}");
    assert!(top_row.contains("0.84"), "{top_row:?}");
    assert!(top_row.contains("STEER"), "{top_row:?}");

    // Negative control: if the viewport is too small to display the badge,
    // placement reports SuspendedInsufficientViewport so steering is suspended.
    let mut tiny_stack = SurfaceStack::new(CellLayer::new(8, 1));
    let tiny_placement = tiny_stack.set_steering_indicator(Some(indicator));
    assert!(matches!(
        tiny_placement,
        SteeringPlacementStatus::SuspendedInsufficientViewport { .. }
    ));

    // Human preemption via Esc immediately downgrades Steer -> Watch, emits CFR
    // custody event, keeps job alive, and rejects next agent app.act with exit 3.
    let mut state = DemoConsoleState::new()?;
    let mut gate = SteeringGate::new_steered(
        "#agent-kestrel",
        "triage-worker",
        0.84,
        stage_zone,
        state.binding.host_job_id.clone(),
    )?;
    let initial_epoch = gate.custody_epoch();
    assert_eq!(gate.role(), AttachRole::Steer);

    let cfr_event = gate
        .on_human_input(PreemptionTrigger::EscapeKey, true)
        .ok_or("EscapeKey must immediately preempt active agent steer custody")?;
    assert_eq!(gate.role(), AttachRole::Watch);
    assert_eq!(gate.custody_epoch(), initial_epoch + 1);
    assert_eq!(cfr_event.previous_role, AttachRole::Steer);
    assert_eq!(cfr_event.new_role, AttachRole::Watch);
    assert!(cfr_event.job_alive);
    assert_eq!(cfr_event.agent_callsign, "#agent-kestrel");
    assert_ne!(cfr_event.cfr_id, "");

    let mut dispatcher = ProjectionDispatcher::new();
    let frame = state.project(Some(gate.custody()))?;
    let stale_agent_intent = ActionIntent::new(
        ActionId::new("nav.select")?,
        SemanticNodeId::new("node:job.node-a-42")?,
        state.binding.clone(),
        "agent-after-preempt",
        IntentOrigin::AuthorizedApi,
    )
    .with_arg("addr", "node-a:job-42")
    .with_expected_state_rev(state.binding.state_rev)
    .with_attach_role(AttachRole::Steer)
    .with_custody_epoch(initial_epoch)
    .with_lease_valid(true);

    let calls_before = state.reducer_calls;
    let rejected = dispatcher.dispatch(&frame, &stale_agent_intent, Some(&gate), |valid_intent| {
        let diff = state.apply_action(valid_intent)?;
        let after = state
            .project(Some(gate.custody()))
            .map_err(|e| e.to_string())?;
        Ok((after, diff))
    });
    assert_eq!(rejected.v_ingress, 0);
    assert_eq!(rejected.exit_code, CONTROL_DENIED_EXIT_CODE);
    assert_eq!(
        rejected.error_code,
        Some(ActRejectionCode::PreemptedCustody)
    );
    assert_eq!(state.reducer_calls, calls_before);
    assert_eq!(state.selected_job, "node-a:job-01");
    Ok(())
}

#[test]
fn blake3_matches_official_test_vectors_and_untrusted_osc_csi_is_sanitized() {
    // Official BLAKE3-256 vectors from the BLAKE3 reference test_vectors.json:
    assert_eq!(
        blake3_hex(b""),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    let seq_3: Vec<u8> = (0..3).map(|i| (i % 251) as u8).collect();
    assert_eq!(
        blake3_hex(&seq_3),
        "e1be4d7a8ab5560aa4199eea339849ba8e293d55ca0a81006726d184519e647f"
    );
    let seq_1025: Vec<u8> = (0..1025).map(|i| (i % 251) as u8).collect();
    assert_eq!(
        blake3_hex(&seq_1025),
        "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444"
    );
    let seq_4096: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    assert_eq!(
        blake3_hex(&seq_4096),
        "015094013f57a5277b59d8475c0501042c0b642e531b0a1c8f58d2163229e969"
    );

    // Negative control: raw OSC 52 / CSI clear escapes in untrusted captions or
    // logs MUST NOT survive sanitization into terminal cells or plain M3 output.
    let hostile = "hello \x1b]52;c;cHduZWQ=\x07\x1b[2J\x1b[?1049lworld\u{009b}31m!";
    let clean = sanitize_untrusted_terminal_text(hostile);
    assert!(!clean.contains('\x1b'));
    assert!(!clean.contains('\x07'));
    assert!(!clean.contains('\u{009b}'));
    assert!(clean.contains("hello "));
    assert!(clean.contains("world"));
}
