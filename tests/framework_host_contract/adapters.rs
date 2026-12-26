use super::contracts::MANIFEST_SOURCE;
use super::source_controls::{
    framework_source_files, production_region, validate_manifest_contract,
    validate_production_framework_source,
};
use super::source_parser::{compact_code, validate_public_method_surface};
use std::error::Error;

#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
use super::contracts::{
    assert_commit, buffer_views, invalid_duplicate_document, positioned_text_document,
};
#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
use cellblit::framework::{FrameworkAdapter, RenderCommand, TerminalHostError};
#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
use cellblit::{CellContent, GraphemePool, OptimizedBuffer, Rgba, Style};

#[test]
fn mechanical_manifest_and_production_framework_controls_hold() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        validate_manifest_contract(MANIFEST_SOURCE),
        Vec::<String>::new()
    );

    let files = framework_source_files()?;
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "dioxus.rs",
            "host.rs",
            "leptos.rs",
            "live.rs",
            "mod.rs",
            "utility.rs",
        ],
        "every production framework file must be included in this control"
    );
    for (name, source) in &files {
        let production = production_region(name, source)?;
        let code = compact_code(&production);
        assert_eq!(
            validate_production_framework_source(&production),
            Vec::<String>::new(),
            "{name} acquired runtime, terminal, input, thread, clock, or process ownership"
        );
        assert_eq!(
            validate_public_method_surface(name, &production),
            Vec::<String>::new(),
            "{name} acquired a pool-free public buffer API or an unapproved document API"
        );
        assert!(!code.contains("default_grapheme_pool"));
        assert!(!code.contains("intern_default"));
        assert!(!code.contains("try_intern_default"));
    }

    let architecture_probe = r#"
        // use harmless_comment::Only;
        const TEXT: &str = "use leptos::ShouldNotMatch; panic!()";
        const PLAIN_CHAR: char = 'x';
        const ESCAPED_CHAR: char = '\n';
        const QUOTE_CHAR: char = '\'';
        const BACKSLASH_CHAR: char = '\\';
        const PLAIN_BYTE: u8 = b'x';
        const ESCAPED_BYTE: u8 = b'\n';
        const QUOTE_BYTE: u8 = b'\'';
        const BACKSLASH_BYTE: u8 = b'\\';
        fn accepts_lifetime(_: &'static str) {}
        const Q: char = '\"';
        const BQ: u8 = b'\"';
        use { crate::local::Thing, dioxus_core as dx, leptos::{self as lp} };
        fn boot() { Terminal::new(); std::process::exit(1); }
    "#;
    let architecture_violations = validate_production_framework_source(architecture_probe);
    assert!(
        architecture_violations
            .iter()
            .any(|violation| violation.contains("dioxus_core"))
    );
    assert!(
        architecture_violations
            .iter()
            .any(|violation| violation.contains(",leptos"))
    );
    assert!(
        architecture_violations
            .iter()
            .any(|violation| violation.contains("Terminal::new("))
    );
    assert!(
        architecture_violations
            .iter()
            .any(|violation| violation.contains("std::process::"))
    );
    assert!(
        !architecture_violations
            .iter()
            .any(|violation| violation.contains("harmless_comment")
                || violation.contains("ShouldNotMatch"))
    );

    let lexical_only_probe = r#"
        // use std::thread as worker;
        const TEXT: &str = "use crate::terminal as tty;";
        const CHARACTER: char = 'i';
        fn accepts_lifetime<'input>(value: &'input str) -> &'input str { value }
    "#;
    assert_eq!(
        validate_production_framework_source(lexical_only_probe),
        Vec::<String>::new()
    );

    for (name, mutation) in [
        (
            "thread",
            "use std::thread as worker; fn run() { let _ = worker::spawn(|| {}); }",
        ),
        (
            "std",
            "use std as platform; fn run() { let _ = platform::thread::spawn(|| {}); }",
        ),
        (
            "std",
            "use ::std as platform; fn run() { let _ = platform::process::Command::new(\"x\"); }",
        ),
        (
            "std",
            "use {std as platform}; fn run() { let _ = platform::thread::spawn(|| {}); }",
        ),
        (
            "crate",
            "use crate::{self as root}; fn run(value: root::input::InputParser) { let _ = value; }",
        ),
        (
            "terminal",
            "use crate::terminal as tty; fn run() { let _ = tty::Terminal::new(); }",
        ),
        (
            "input",
            "use crate::input::{self as events, KeyEvent}; fn run(_: events::InputParser) {}",
        ),
        (
            "process",
            "use std::{process::{Command as Cmd}, sync::Arc}; fn run() { let _ = Cmd::new(\"x\"); }",
        ),
    ] {
        assert!(
            validate_production_framework_source(mutation)
                .iter()
                .any(|violation| violation.contains("forbidden architecture")
                    && violation.contains(name)),
            "aliased or grouped {name} import escaped the architecture validator"
        );
    }
    assert!(
        validate_production_framework_source(
            "extern crate std as platform; fn run() { let _ = platform::thread::spawn(|| {}); }"
        )
        .iter()
        .any(|violation| violation.contains("externcrate"))
    );
    assert!(
        validate_production_framework_source(
            "use r#std as platform; fn run() { let _ = platform::thread::spawn(|| {}); }"
        )
        .iter()
        .any(|violation| violation.contains("r#"))
    );

    let forced_failure = ["pan", "ic!(\"negative control\");"].concat();
    let failure_probe = format!("fn bad() {{ {forced_failure} }}");
    assert!(
        validate_production_framework_source(&failure_probe)
            .iter()
            .any(|violation| violation.contains("panic!("))
    );
    assert!(
        validate_production_framework_source(
            "fn bad(value: Option<u8>) { let _ = Option::unwrap(value); }"
        )
        .iter()
        .any(|violation| violation.contains("qualified failure unwrap"))
    );
    assert!(
        validate_production_framework_source(
            "fn bad(value: Option<u8>) { let extract = Option::<u8>::unwrap; let _ = extract(value); }"
        )
        .iter()
        .any(|violation| violation.contains("qualified failure unwrap"))
    );
    assert!(
        validate_production_framework_source(
            "fn bad(value: Option<u8>) { let _ = value.r#expect(\"value\"); }"
        )
        .iter()
        .any(|violation| violation.contains("r#"))
    );

    let alias_mutation = MANIFEST_SOURCE.replacen(
        "tracing = \"0.1.44\"",
        "tracing = { version = \"0.1.44\", package = \"arbitrary-renderer-package\" }",
        1,
    );
    assert_ne!(alias_mutation, MANIFEST_SOURCE);
    assert!(
        validate_manifest_contract(&alias_mutation)
            .iter()
            .any(|violation| violation.contains("tracing")
                && violation.contains("arbitrary-renderer-package")
                && violation.contains("expected canonical package tracing"))
    );
    let quoted_alias_mutation = MANIFEST_SOURCE.replacen(
        "tracing = \"0.1.44\"",
        "tracing = { version = \"0.1.44\", \"package\" = \"arbitrary-renderer-package\" }",
        1,
    );
    assert_ne!(quoted_alias_mutation, MANIFEST_SOURCE);
    assert!(
        validate_manifest_contract(&quoted_alias_mutation)
            .iter()
            .any(|violation| violation.contains("tracing")
                && violation.contains("arbitrary-renderer-package")
                && violation.contains("expected canonical package tracing"))
    );
    let escaped_quoted_alias_mutation = MANIFEST_SOURCE.replacen(
        "tracing = \"0.1.44\"",
        r#"tracing = { version = "0.1.44", "\u0070ackage" = "arbitrary-renderer-package" }"#,
        1,
    );
    assert_ne!(escaped_quoted_alias_mutation, MANIFEST_SOURCE);
    assert!(
        validate_manifest_contract(&escaped_quoted_alias_mutation)
            .iter()
            .any(|violation| violation.contains("tracing")
                && violation.contains("arbitrary-renderer-package")
                && violation.contains("expected canonical package tracing"))
    );
    let escaped_subtable_alias_mutation = format!(
        "{}\n[dependencies.tracing]\nversion = \"0.1.44\"\n\"\\u0070ackage\" = \"arbitrary-renderer-package\"\n",
        MANIFEST_SOURCE.replacen("tracing = \"0.1.44\"", "", 1)
    );
    assert!(
        validate_manifest_contract(&escaped_subtable_alias_mutation)
            .iter()
            .any(|violation| violation.contains("tracing")
                && violation.contains("arbitrary-renderer-package")
                && violation.contains("expected canonical package tracing"))
    );
    let escaped_header_alias_mutation = format!(
        "{}\n[dependencies.\"\\u0074racing\"]\nversion = \"0.1.44\"\n\"\\u0070ackage\" = \"arbitrary-renderer-package\"\n",
        MANIFEST_SOURCE.replacen("tracing = \"0.1.44\"", "", 1)
    );
    assert!(
        validate_manifest_contract(&escaped_header_alias_mutation)
            .iter()
            .any(|violation| violation.contains("tracing")
                && violation.contains("arbitrary-renderer-package")
                && violation.contains("expected canonical package tracing"))
    );

    let dependency_subtable_mutation =
        format!("{MANIFEST_SOURCE}\n[dependencies.subtable-extra]\nversion = \"1\"\n");
    assert!(
        validate_manifest_contract(&dependency_subtable_mutation)
            .iter()
            .any(|violation| violation.contains("subtable-extra"))
    );

    let target_dependency_mutation =
        format!("{MANIFEST_SOURCE}\n[target.'cfg(unix)'.dependencies]\ntarget-extra = \"1\"\n");
    assert!(
        validate_manifest_contract(&target_dependency_mutation)
            .iter()
            .any(|violation| violation.contains("target-extra"))
    );

    let target_dependency_subtable_mutation = format!(
        "{MANIFEST_SOURCE}\n[target.'cfg(unix)'.dependencies.target-subtable-extra]\nversion = \"1\"\n"
    );
    assert!(
        validate_manifest_contract(&target_dependency_subtable_mutation)
            .iter()
            .any(|violation| violation.contains("target-subtable-extra"))
    );

    let target_duplicate_mutation =
        format!("{MANIFEST_SOURCE}\n[target.'cfg(unix)'.dependencies]\ntracing = \"0.1.44\"\n");
    assert!(
        validate_manifest_contract(&target_duplicate_mutation)
            .iter()
            .any(
                |violation| violation.contains("duplicate effective normal dependency keys")
                    && violation.contains("tracing")
            )
    );

    let excluded_dependency_mutation = format!(
        "{MANIFEST_SOURCE}\n[build-dependencies.build-only]\nversion = \"1\"\n\
         [target.'cfg(unix)'.dev-dependencies.target-dev-only]\nversion = \"1\"\n"
    );
    assert_eq!(
        validate_manifest_contract(&excluded_dependency_mutation),
        Vec::<String>::new()
    );

    let feature_mutation = MANIFEST_SOURCE.replacen(
        "framework-dioxus = []",
        "framework-dioxus = [\"dep:tracing\"]",
        1,
    );
    assert_ne!(feature_mutation, MANIFEST_SOURCE);
    assert!(
        validate_manifest_contract(&feature_mutation)
            .iter()
            .any(|violation| violation.contains("feature arrays"))
    );
    Ok(())
}

#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
fn legacy_commands() -> Vec<RenderCommand> {
    vec![RenderCommand::Text {
        x: 1,
        y: 1,
        text: "LEGACY".to_owned(),
        fg: Rgba::GREEN,
        bg: Rgba::BLUE,
    }]
}

#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
fn assert_legacy_commands(commands: &[RenderCommand]) {
    assert!(matches!(
        commands,
        [RenderCommand::Text {
            x,
            y,
            text,
            fg,
            bg,
        }] if *x == 1
            && *y == 1
            && text == "LEGACY"
            && *fg == Rgba::GREEN
            && *bg == Rgba::BLUE
    ));
}

#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
fn assert_legacy_frame(buffer: &OptimizedBuffer, background: Rgba) {
    assert_eq!(
        buffer.get(0, 0).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, background))
    );
    assert_eq!(
        buffer
            .get(1, 1)
            .map(|cell| (cell.content, cell.fg, cell.bg)),
        Some((CellContent::Char('L'), Rgba::GREEN, Rgba::BLUE))
    );
    assert_eq!(
        buffer
            .get(6, 1)
            .map(|cell| (cell.content, cell.fg, cell.bg)),
        Some((CellContent::Char('Y'), Rgba::GREEN, Rgba::BLUE))
    );
}

#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
macro_rules! adapter_contract_tests {
    ($module:ident, $adapter:ty) => {
        mod $module {
            use super::{
                CellContent, Error, FrameworkAdapter, GraphemePool, OptimizedBuffer, Rgba, Style,
                TerminalHostError, assert_commit, assert_legacy_commands, assert_legacy_frame,
                buffer_views, invalid_duplicate_document, legacy_commands, positioned_text_document,
            };

            #[test]
            fn invalid_first_and_replacement_roll_back_all_state()
            -> Result<(), Box<dyn Error>> {
                let mut adapter = <$adapter>::new();
                adapter.set_background(Rgba::RED);
                adapter.set_commands(legacy_commands());

                assert!(matches!(
                    adapter.set_document(invalid_duplicate_document(Rgba::GREEN)),
                    Err(TerminalHostError::DuplicateId { ref id }) if id == "duplicate"
                ));
                assert_eq!(adapter.document_revision(), None);
                assert_legacy_commands(&FrameworkAdapter::render_commands(&adapter));
                let mut pool = GraphemePool::new();
                let mut first = OptimizedBuffer::new(12, 3);
                adapter.render_active_to_buffer_with_pool(&mut first, &mut pool);
                assert_legacy_frame(&first, Rgba::RED);

                assert_commit(
                    adapter.set_document(positioned_text_document("LONG", Rgba::BLUE))?,
                    1,
                    1,
                );
                adapter.set_background(Rgba::GREEN);
                let mut before = OptimizedBuffer::new(12, 3);
                adapter.render_active_to_buffer_with_pool(&mut before, &mut pool);
                let before_views = buffer_views(&before);
                assert_eq!(
                    before.get(0, 0).map(|cell| (cell.content, cell.bg)),
                    Some((CellContent::Empty, Rgba::BLUE))
                );
                assert_eq!(
                    before
                        .get(2, 1)
                        .map(|cell| (cell.content, cell.fg, cell.bg)),
                    Some((CellContent::Char('L'), Rgba::WHITE, Rgba::BLUE))
                );
                assert_legacy_commands(&FrameworkAdapter::render_commands(&adapter));

                assert!(matches!(
                    adapter.set_document(invalid_duplicate_document(Rgba::WHITE)),
                    Err(TerminalHostError::DuplicateId { ref id }) if id == "duplicate"
                ));
                assert_eq!(adapter.document_revision(), Some(1));
                let mut after = OptimizedBuffer::new(12, 3);
                adapter.render_active_to_buffer_with_pool(&mut after, &mut pool);
                assert_eq!(buffer_views(&after), before_views);
                assert_eq!(
                    after.get(0, 0).map(|cell| cell.bg),
                    Some(Rgba::BLUE),
                    "failed replacement changed the document background"
                );
                assert_legacy_commands(&FrameworkAdapter::render_commands(&adapter));

                let mut trait_buffer = OptimizedBuffer::new(12, 3);
                FrameworkAdapter::render_to_buffer(&adapter, &mut trait_buffer);
                assert_legacy_frame(&trait_buffer, Rgba::GREEN);

                adapter.clear_document();
                assert_eq!(adapter.document_revision(), None);
                let mut resumed = OptimizedBuffer::new(12, 3);
                adapter.render_active_to_buffer_with_pool(&mut resumed, &mut pool);
                assert_legacy_frame(&resumed, Rgba::GREEN);
                assert_legacy_commands(&FrameworkAdapter::render_commands(&adapter));
                assert_eq!(pool.active_count(), 0);

                adapter.clear_document();
                assert_eq!(adapter.document_revision(), None);
                assert_legacy_commands(&FrameworkAdapter::render_commands(&adapter));
                let mut second_clear = OptimizedBuffer::new(12, 3);
                second_clear.fill_rect(0, 0, 12, 3, Rgba::WHITE);
                adapter.render_active_to_buffer_with_pool(&mut second_clear, &mut pool);
                assert_legacy_frame(&second_clear, Rgba::GREEN);
                assert_legacy_commands(&FrameworkAdapter::render_commands(&adapter));
                assert_eq!(pool.active_count(), 0);
                Ok(())
            }

            #[test]
            fn mode_transitions_clear_stale_cells_and_release_pool()
            -> Result<(), Box<dyn Error>> {
                let mut adapter = <$adapter>::new();
                adapter.set_background(Rgba::RED);
                adapter.set_commands(legacy_commands());
                assert_commit(
                    adapter.set_document(positioned_text_document("LONG", Rgba::BLUE))?,
                    1,
                    1,
                );

                let mut pool = GraphemePool::new();
                let mut buffer = OptimizedBuffer::new(12, 3);
                buffer.draw_text_with_pool(
                    &mut pool,
                    0,
                    0,
                    "a\u{301}",
                    Style::fg(Rgba::RED),
                );
                assert_eq!(pool.active_count(), 1);
                adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
                assert_eq!(pool.active_count(), 0);
                assert_eq!(
                    buffer.get(5, 1).map(|cell| cell.content),
                    Some(CellContent::Char('G'))
                );

                adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
                assert_eq!(pool.active_count(), 0);
                assert_commit(
                    adapter.set_document(positioned_text_document("S", Rgba::WHITE))?,
                    2,
                    1,
                );
                assert_eq!(adapter.document_revision(), Some(2));
                adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
                assert_eq!(
                    buffer
                        .get(2, 1)
                        .map(|cell| (cell.content, cell.fg, cell.bg)),
                    Some((CellContent::Char('S'), Rgba::WHITE, Rgba::WHITE))
                );
                for x in 3..=5 {
                    assert_eq!(
                        buffer.get(x, 1).map(|cell| (cell.content, cell.bg)),
                        Some((CellContent::Empty, Rgba::WHITE)),
                        "document replacement left stale cell {x}"
                    );
                }

                buffer.draw_text_with_pool(
                    &mut pool,
                    10,
                    2,
                    "b\u{301}",
                    Style::fg(Rgba::RED),
                );
                assert_eq!(pool.active_count(), 1);
                adapter.set_commands(legacy_commands());
                assert_eq!(adapter.document_revision(), None);
                adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
                assert_eq!(pool.active_count(), 0);
                assert_legacy_frame(&buffer, Rgba::RED);
                assert_legacy_commands(&FrameworkAdapter::render_commands(&adapter));

                assert_commit(
                    adapter.set_document(positioned_text_document("NEW", Rgba::BLUE))?,
                    1,
                    1,
                );
                assert_eq!(adapter.document_revision(), Some(1));
                adapter.clear_document();
                assert_eq!(adapter.document_revision(), None);
                adapter.render_active_to_buffer_with_pool(&mut buffer, &mut pool);
                assert_legacy_frame(&buffer, Rgba::RED);
                assert_eq!(pool.active_count(), 0);
                Ok(())
            }
        }
    };
}

#[cfg(feature = "framework-dioxus")]
adapter_contract_tests!(
    dioxus_adapter_contract,
    cellblit::framework::dioxus::DioxusAdapter
);

#[cfg(feature = "framework-leptos")]
adapter_contract_tests!(
    leptos_adapter_contract,
    cellblit::framework::leptos::LeptosAdapter
);
