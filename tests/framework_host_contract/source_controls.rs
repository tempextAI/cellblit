use super::contracts::{
    DIOXUS_SOURCE, DRAWING_SOURCE, FRAMEWORK_MOD_SOURCE, HOST_SOURCE, LEPTOS_SOURCE, test_error,
};
use super::source_parser::{
    assert_function_type, before_unit_tests, compact_code, framework_mod_production,
    required_between, rust_tokens, source_code_only, validate_profile_scoped_fallback,
    validate_public_method_surface,
};
use cellblit::buffer::OptimizedBuffer;
use cellblit::framework::{
    TerminalClassError, TerminalClassStyle, TerminalDocument, TerminalHost, TerminalHostCommit,
    TerminalHostError, TerminalHostLimits, WidthProfile, WidthProfileError,
    resolve_terminal_classes,
};
use cellblit::{GraphemePool, WidthMethod};
use std::collections::BTreeSet;
use std::error::Error;
use std::io;
use std::path::Path;

#[test]
pub fn mechanical_source_shape_control_requires_document_pools() -> Result<(), Box<dyn Error>> {
    // Rust has no stable reflection for absence-of-method checks. This test is
    // deliberately a mechanical source-shape control plus public fn-pointer
    // compilation, and its injected mutation proves the pool check is active.
    assert_function_type::<fn() -> TerminalHost>(TerminalHost::new);
    assert_function_type::<fn(TerminalHostLimits) -> Result<TerminalHost, TerminalHostError>>(
        TerminalHost::try_with_limits,
    );
    assert_function_type::<
        fn(&mut TerminalHost, TerminalDocument) -> Result<TerminalHostCommit, TerminalHostError>,
    >(TerminalHost::replace_document);
    assert_function_type::<
        fn(
            &mut TerminalHost,
            TerminalDocument,
            WidthProfile,
        ) -> Result<TerminalHostCommit, TerminalHostError>,
    >(TerminalHost::replace_document_with_profile);
    assert_function_type::<fn(&TerminalHost, &mut OptimizedBuffer, &mut GraphemePool, f64)>(
        TerminalHost::render_to_buffer,
    );
    assert_function_type::<fn(&mut TerminalHost) -> Result<TerminalHostCommit, TerminalHostError>>(
        TerminalHost::clear,
    );
    assert_function_type::<fn(&str) -> Result<TerminalClassStyle, TerminalClassError>>(
        resolve_terminal_classes,
    );
    assert_function_type::<fn() -> Result<WidthProfile, WidthProfileError>>(WidthProfile::current);
    assert_function_type::<fn(WidthMethod) -> WidthProfile>(WidthProfile::new);
    assert_function_type::<fn(&WidthProfile, char, usize) -> Result<WidthProfile, WidthProfileError>>(
        WidthProfile::try_with_override,
    );

    let host_production = before_unit_tests(HOST_SOURCE);
    assert_eq!(
        validate_public_method_surface("host.rs", host_production),
        Vec::<String>::new()
    );
    for (name, source) in [("dioxus.rs", DIOXUS_SOURCE), ("leptos.rs", LEPTOS_SOURCE)] {
        assert_eq!(
            validate_public_method_surface(name, before_unit_tests(source)),
            Vec::<String>::new()
        );
    }

    let mod_production = framework_mod_production(FRAMEWORK_MOD_SOURCE)?;
    assert_eq!(
        validate_public_method_surface("mod.rs", &mod_production),
        Vec::<String>::new()
    );
    let trait_region = required_between(
        &mod_production,
        "pub trait FrameworkAdapter {",
        "pub(super) fn render_legacy_commands",
    )?;
    let trait_code = compact_code(trait_region);
    assert_eq!(
        trait_code,
        "pubtraitFrameworkAdapter{fnrender_commands(&self)->Vec<RenderCommand>;fnrender_to_buffer(&self,buffer:&mutOptimizedBuffer){letcommands=self.render_commands();render_legacy_commands(buffer,Rgba::BLACK,&commands);}}"
    );

    let catalogue = required_between(
        host_production,
        "pub enum TerminalNode {",
        "/// Configurable document limits.",
    )?;
    let variants: Vec<&str> = catalogue
        .lines()
        .filter(|line| line.starts_with("    ") && !line.starts_with("        "))
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("///") && *line != "},")
        .collect();
    assert_eq!(variants, vec!["Box {", "Text {"]);
    assert!(host_production.contains("#[non_exhaustive]\npub enum TerminalNode"));
    let host_code = compact_code(host_production);
    assert!(!host_code.contains("pubfnregister"));
    assert!(!host_code.contains("constructorregistry"));

    let host_mutation = format!(
        "{host_production}\nimpl TerminalHost {{ pub fn draw_document(&self, document: TerminalDocument, buffer: &mut OptimizedBuffer) {{ let _ = (document, buffer); }} }}"
    );
    let host_violations = validate_public_method_surface("host.rs", &host_mutation);
    assert!(
        host_violations
            .iter()
            .any(|violation| violation.contains("draw_document")
                && violation.contains("without GraphemePool"))
    );
    assert!(
        host_violations
            .iter()
            .any(|violation| violation.contains("unapproved TerminalDocument method"))
    );

    let dioxus_production = before_unit_tests(DIOXUS_SOURCE);
    let adapter_mutation = format!(
        "{dioxus_production}\nimpl DioxusAdapter {{ pub fn present_active(&self, buffer: &mut OptimizedBuffer) {{ let _ = buffer; }} }}"
    );
    let adapter_violations = validate_public_method_surface("dioxus.rs", &adapter_mutation);
    assert!(adapter_violations.iter().any(|violation| {
        violation.contains("present_active") && violation.contains("without GraphemePool")
    }));

    let async_mutation = format!(
        "{dioxus_production}\nimpl DioxusAdapter {{ pub async fn flush_async(&self, buffer: &mut OptimizedBuffer) {{ let _ = buffer; }} }}"
    );
    let async_violations = validate_public_method_surface("dioxus.rs", &async_mutation);
    assert!(async_violations.iter().any(|violation| {
        violation.contains("flush_async") && violation.contains("without GraphemePool")
    }));

    let const_mutation = format!(
        "{dioxus_production}\nimpl DioxusAdapter {{ pub const fn inspect_buffer(&self, buffer: &OptimizedBuffer) {{ let _ = buffer; }} }}"
    );
    let const_violations = validate_public_method_surface("dioxus.rs", &const_mutation);
    assert!(const_violations.iter().any(|violation| {
        violation.contains("inspect_buffer") && violation.contains("without GraphemePool")
    }));

    let trait_mutation = format!(
        "{mod_production}\npub trait PoolFreePresenter {{ fn draw_frame(&self, buffer: &mut OptimizedBuffer); }}"
    );
    let trait_violations = validate_public_method_surface("mod.rs", &trait_mutation);
    assert!(trait_violations.iter().any(|violation| {
        violation.contains("trait PoolFreePresenter::draw_frame")
            && violation.contains("without GraphemePool")
    }));
    Ok(())
}

#[test]
pub fn mechanical_retained_profile_fallback_routes_failed_interning_to_blanks() {
    assert_eq!(
        validate_profile_scoped_fallback(DRAWING_SOURCE),
        Vec::<String>::new()
    );

    let width_mutation = DRAWING_SOURCE.replacen("width.max(1)", "width", 1);
    assert_ne!(width_mutation, DRAWING_SOURCE);
    assert!(
        validate_profile_scoped_fallback(&width_mutation)
            .iter()
            .any(|violation| { violation.contains("width.max(1)") })
    );

    let infallible_mutation = DRAWING_SOURCE.replacen(
        "pool.try_intern_with_width(grapheme, width)",
        "Some(pool.intern(grapheme))",
        1,
    );
    assert_ne!(infallible_mutation, DRAWING_SOURCE);
    assert!(
        validate_profile_scoped_fallback(&infallible_mutation)
            .iter()
            .any(|violation| violation.contains("fallible interning"))
    );
}

pub fn framework_source_files() -> Result<Vec<(String, String)>, io::Error> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/framework");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&directory)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("rs") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| test_error("framework source filename is not UTF-8"))?
            .to_owned();
        let source = if name == "host.rs" {
            format!(
                "{}\n{}",
                std::fs::read_to_string(directory.join("host/types.rs"))?,
                std::fs::read_to_string(directory.join("host/implementation.rs"))?,
            )
        } else {
            std::fs::read_to_string(path)?
        };
        files.push((name, source));
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

pub fn production_region(name: &str, source: &str) -> Result<String, io::Error> {
    if name == "mod.rs" {
        framework_mod_production(source)
    } else {
        Ok(before_unit_tests(source).to_owned())
    }
}

pub fn forbidden_architecture_hits(code: &str) -> Vec<&'static str> {
    const PATTERNS: [&str; 32] = [
        "dioxus::",
        "dioxus_core",
        "usedioxus",
        "{dioxus",
        ",dioxus",
        "leptos::",
        "useleptos",
        "{leptos",
        ",leptos",
        "tachys",
        "reactive_graph",
        "tailwind",
        "css::",
        "javascript::",
        "tokio::",
        "std::thread::",
        "std::process::",
        "std::time::",
        "process::exit(",
        "terminal::",
        "input::",
        "Terminal::new(",
        "Terminal::enter(",
        "enable_raw_mode(",
        "disable_raw_mode(",
        "InputParser",
        "focus_next(",
        "focus_previous(",
        "request_frame(",
        "schedule_frame(",
        "externcrate",
        "r#",
    ];
    PATTERNS
        .into_iter()
        .filter(|pattern| code.contains(pattern))
        .collect()
}

pub fn forbidden_import_hits(code: &str) -> Vec<String> {
    const PROHIBITED_NAMES: [&str; 13] = [
        "dioxus",
        "dioxus_core",
        "input",
        "javascript",
        "leptos",
        "process",
        "reactive_graph",
        "runtime",
        "tachys",
        "tailwind",
        "terminal",
        "tokio",
        "css",
    ];
    let tokens = rust_tokens(code);
    let mut hits = BTreeSet::new();
    for (use_index, token) in tokens.iter().enumerate() {
        if token.text != "use" {
            continue;
        }
        let statement = tokens[use_index + 1..]
            .iter()
            .take_while(|token| token.text != ";")
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>();
        if statement.contains(&"as") {
            hits.insert(format!(
                "forbidden architecture import alias {}",
                statement.join(" ")
            ));
        }
        for name in statement {
            if PROHIBITED_NAMES.contains(&name) || matches!(name, "thread" | "time") {
                hits.insert(format!("forbidden architecture import {name}"));
            }
        }
    }
    hits.into_iter().collect()
}

pub fn validate_production_framework_source(source: &str) -> Vec<String> {
    let source_code = source_code_only(source);
    let code = compact_code(&source_code);
    forbidden_architecture_hits(&code)
        .into_iter()
        .map(|pattern| format!("forbidden architecture token {pattern}"))
        .chain(forbidden_import_hits(&source_code))
        .chain(forbidden_qualified_failure_hits(&source_code))
        .chain(
            forbidden_failure_hits(&code)
                .into_iter()
                .map(|pattern| format!("forbidden failure token {pattern}")),
        )
        .collect()
}

pub fn forbidden_qualified_failure_hits(code: &str) -> Vec<String> {
    let tokens = rust_tokens(code);
    tokens
        .windows(3)
        .filter(|window| {
            window[0].text == ":"
                && window[1].text == ":"
                && matches!(window[2].text.as_str(), "unwrap" | "expect")
        })
        .map(|window| format!("forbidden qualified failure {}", window[2].text))
        .collect()
}

pub fn forbidden_failure_hits(code: &str) -> Vec<&'static str> {
    const PATTERNS: [&str; 10] = [
        ".unwrap(",
        ".expect(",
        "panic!(",
        "std::panic::",
        "todo!(",
        "unimplemented!(",
        "unsafe{",
        "unsafefn",
        "unsafeimpl",
        "unsafeextern",
    ];
    PATTERNS
        .into_iter()
        .filter(|pattern| code.contains(pattern))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyEntry {
    key: String,
    package: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NormalDependencySection {
    Other,
    List,
    Subtable(String),
}

pub fn toml_path_segments(header: &str) -> Option<Vec<String>> {
    let inner = header.strip_prefix('[')?.strip_suffix(']')?;
    if inner.starts_with('[') || inner.ends_with(']') {
        return None;
    }
    let mut segments = Vec::new();
    let mut segment = String::new();
    let mut quote = None;
    let mut escaped = false;
    for character in inner.chars() {
        if let Some(delimiter) = quote {
            segment.push(character);
            if delimiter == '"' && escaped {
                escaped = false;
            } else if delimiter == '"' && character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
        } else {
            match character {
                '\'' | '"' => {
                    segment.push(character);
                    quote = Some(character);
                }
                '.' => {
                    segments.push(toml_bare_or_quoted_key(segment.trim()));
                    segment.clear();
                }
                _ => segment.push(character),
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    segments.push(toml_bare_or_quoted_key(segment.trim()));
    Some(segments)
}

pub fn normal_dependency_section(header: &str) -> NormalDependencySection {
    let Some(segments) = toml_path_segments(header) else {
        return NormalDependencySection::Other;
    };
    let dependency_index = if segments.first().map(String::as_str) == Some("dependencies") {
        Some(0)
    } else if segments.first().map(String::as_str) == Some("target")
        && segments.get(2).map(String::as_str) == Some("dependencies")
    {
        Some(2)
    } else {
        None
    };
    let Some(dependency_index) = dependency_index else {
        return NormalDependencySection::Other;
    };
    match segments.get(dependency_index + 1) {
        Some(key) if !key.is_empty() => NormalDependencySection::Subtable(key.clone()),
        Some(_) => NormalDependencySection::Other,
        None => NormalDependencySection::List,
    }
}

pub fn toml_assignment(line: &str) -> Option<(&str, &str)> {
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if let Some(delimiter) = quote {
            if delimiter == '"' && escaped {
                escaped = false;
            } else if delimiter == '"' && character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
        } else {
            match character {
                '\'' | '"' => quote = Some(character),
                '=' => return Some((&line[..index], &line[index + 1..])),
                _ => {}
            }
        }
    }
    None
}

pub fn toml_bare_or_quoted_key(key: &str) -> String {
    let key = key.trim();
    if key.len() >= 2
        && ((key.starts_with('"') && key.ends_with('"'))
            || (key.starts_with('\'') && key.ends_with('\'')))
    {
        toml_string(key).unwrap_or_else(|| key.to_owned())
    } else {
        key.to_owned()
    }
}

pub fn toml_string(value: &str) -> Option<String> {
    let value = value.trim_start();
    let delimiter = value.chars().next()?;
    if !matches!(delimiter, '\'' | '"') {
        return None;
    }
    let mut result = String::new();
    let mut characters = value[delimiter.len_utf8()..].chars();
    while let Some(character) = characters.next() {
        if character == delimiter {
            return Some(result);
        }
        if delimiter == '"' && character == '\\' {
            let escaped = characters.next()?;
            match escaped {
                'b' => result.push('\u{0008}'),
                't' => result.push('\t'),
                'n' => result.push('\n'),
                'f' => result.push('\u{000C}'),
                'r' => result.push('\r'),
                '"' => result.push('"'),
                '\\' => result.push('\\'),
                'u' | 'U' => {
                    let digits = if escaped == 'u' { 4 } else { 8 };
                    let mut scalar = 0_u32;
                    for _ in 0..digits {
                        scalar = scalar
                            .checked_mul(16)?
                            .checked_add(characters.next()?.to_digit(16)?)?;
                    }
                    result.push(char::from_u32(scalar)?);
                }
                _ => return None,
            }
        } else {
            result.push(character);
        }
    }
    None
}

pub fn package_override(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if matches!(byte, b'\'' | b'"') {
            let start = index;
            let delimiter = byte;
            index += 1;
            let mut escaped = false;
            while index < bytes.len() {
                let current = bytes[index];
                if delimiter == b'"' && escaped {
                    escaped = false;
                } else if delimiter == b'"' && current == b'\\' {
                    escaped = true;
                } else if current == delimiter {
                    index += 1;
                    break;
                }
                index += 1;
            }
            let key = toml_string(&value[start..])?;
            if key != "package" {
                continue;
            }
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if bytes.get(index) != Some(&b'=') {
                continue;
            }
            return toml_string(&value[index + 1..]);
        }
        if byte == b'#' {
            break;
        }
        if byte == b',' || byte == b'{' || byte == b'}' || byte.is_ascii_whitespace() {
            index += 1;
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'_' | b'-'))
            {
                index += 1;
            }
            if &value[start..index] != "package" {
                continue;
            }
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if bytes.get(index) != Some(&b'=') {
                continue;
            }
            return toml_string(&value[index + 1..]);
        }
        index += 1;
    }
    None
}

pub fn dependency_entries(manifest: &str) -> Result<Vec<DependencyEntry>, io::Error> {
    let mut entries = Vec::new();
    let mut section = NormalDependencySection::Other;
    let mut current_subtable = None;
    let mut found_normal_section = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = normal_dependency_section(trimmed);
            current_subtable = None;
            match &section {
                NormalDependencySection::List => found_normal_section = true,
                NormalDependencySection::Subtable(key) => {
                    found_normal_section = true;
                    entries.push(DependencyEntry {
                        key: key.clone(),
                        package: key.clone(),
                    });
                    current_subtable = Some(entries.len() - 1);
                }
                NormalDependencySection::Other => {}
            }
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        match &section {
            NormalDependencySection::List => {
                let (key, value) = toml_assignment(trimmed)
                    .ok_or_else(|| test_error("dependency entry is missing '='"))?;
                let key = toml_bare_or_quoted_key(key);
                let package = package_override(value).unwrap_or_else(|| key.clone());
                entries.push(DependencyEntry { key, package });
            }
            NormalDependencySection::Subtable(_) => {
                let (key, value) = toml_assignment(trimmed)
                    .ok_or_else(|| test_error("dependency subtable entry is missing '='"))?;
                if toml_bare_or_quoted_key(key) == "package" {
                    let package = toml_string(value)
                        .ok_or_else(|| test_error("dependency package must be a TOML string"))?;
                    if let Some(entry) = current_subtable.and_then(|index| entries.get_mut(index)) {
                        entry.package = package;
                    }
                }
            }
            NormalDependencySection::Other => {}
        }
    }
    if !found_normal_section {
        return Err(test_error("required normal dependency section is missing"));
    }
    Ok(entries)
}

pub fn validate_manifest_contract(manifest: &str) -> Vec<String> {
    const CANONICAL_DEPENDENCIES: [&str; 22] = [
        "anstyle",
        "base64",
        "bitflags",
        "cpal",
        "flate2",
        "gif",
        "image-webp",
        "libc",
        "moxcms",
        "nanomp3",
        "png",
        "pulldown-cmark",
        "qrcode",
        "ropey",
        "tracing",
        "unicase",
        "unicode-bidi",
        "unicode-normalization",
        "unicode-segmentation",
        "unicode-width",
        "vt100",
        "zune-jpeg",
    ];
    let mut violations = Vec::new();
    let leptos_features = manifest
        .lines()
        .filter(|line| line.trim() == "framework-leptos = []")
        .count();
    let dioxus_features = manifest
        .lines()
        .filter(|line| line.trim() == "framework-dioxus = []")
        .count();
    if leptos_features != 1 || dioxus_features != 1 {
        violations.push("framework feature arrays are not exact empty arrays".to_owned());
    }

    let entries = match dependency_entries(manifest) {
        Ok(entries) => entries,
        Err(error) => {
            violations.push(error.to_string());
            return violations;
        }
    };
    if entries.len() != CANONICAL_DEPENDENCIES.len() {
        violations.push(format!(
            "effective normal dependency entry count changed: expected {}, got {}",
            CANONICAL_DEPENDENCIES.len(),
            entries.len()
        ));
    }
    let mut keys = BTreeSet::new();
    let mut duplicate_keys = BTreeSet::new();
    for entry in &entries {
        if !keys.insert(entry.key.as_str()) {
            duplicate_keys.insert(entry.key.as_str());
        }
    }
    if !duplicate_keys.is_empty() {
        violations.push(format!(
            "duplicate effective normal dependency keys: {duplicate_keys:?}"
        ));
    }
    let canonical_keys: BTreeSet<&str> = CANONICAL_DEPENDENCIES.into_iter().collect();
    if keys != canonical_keys {
        violations.push(format!(
            "effective normal dependency keys/count changed: expected {} canonical keys, got {keys:?}",
            CANONICAL_DEPENDENCIES.len()
        ));
    }
    for entry in &entries {
        if entry.package != entry.key {
            violations.push(format!(
                "dependency key {} resolves to package {}; expected canonical package {}",
                entry.key, entry.package, entry.key
            ));
        }
    }
    violations
}
