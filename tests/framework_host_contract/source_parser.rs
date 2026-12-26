use super::contracts::test_error;
use std::io;

pub fn required_between<'a>(source: &'a str, start: &str, end: &str) -> Result<&'a str, io::Error> {
    let start_index = source
        .find(start)
        .ok_or_else(|| test_error("required source-shape start marker is missing"))?;
    let after_start = &source[start_index..];
    let end_index = after_start
        .find(end)
        .ok_or_else(|| test_error("required source-shape end marker is missing"))?;
    Ok(&after_start[..end_index])
}

fn unicode_escape_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start;
    let mut has_digit = false;
    while let Some(byte) = bytes.get(index) {
        if *byte == b'}' {
            break;
        }
        if !byte.is_ascii_hexdigit() && *byte != b'_' {
            return None;
        }
        has_digit |= byte.is_ascii_hexdigit();
        index += 1;
    }
    (has_digit && bytes.get(index) == Some(&b'}')).then_some(index + 1)
}

pub fn char_literal_end(source: &str, quote: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let content = quote + 1;
    let first = *bytes.get(content)?;
    let closing = if first == b'\\' {
        let escape = content + 1;
        match *bytes.get(escape)? {
            b'x' => {
                let digits = bytes.get(escape + 1..escape + 3)?;
                if !digits.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                escape + 3
            }
            b'u' if bytes.get(escape + 1) == Some(&b'{') => unicode_escape_end(bytes, escape + 2)?,
            b'\n' | b'\r' => return None,
            _ => escape + 1,
        }
    } else {
        let character = source.get(content..)?.chars().next()?;
        if matches!(character, '\'' | '\n' | '\r') {
            return None;
        }
        content + character.len_utf8()
    };
    (bytes.get(closing) == Some(&b'\'')).then_some(closing + 1)
}

fn step_block_comment(bytes: &[u8], index: usize, block_depth: &mut u32) -> usize {
    if bytes.get(index..index + 2) == Some(b"/*") {
        *block_depth += 1;
        index + 2
    } else if bytes.get(index..index + 2) == Some(b"*/") {
        *block_depth -= 1;
        index + 2
    } else {
        index + 1
    }
}

const fn consume_line_comment(bytes: &[u8], start: usize) -> usize {
    let mut index = start;
    while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
    }
    if index < bytes.len() {
        index + 1
    } else {
        index
    }
}

fn consume_char_literal(
    source: &str,
    bytes: &[u8],
    index: usize,
    code: &mut String,
) -> Option<usize> {
    if bytes[index] == b'b'
        && bytes.get(index + 1) == Some(&b'\'')
        && let Some(end) = char_literal_end(source, index + 1)
    {
        code.push_str("b''");
        return Some(end);
    }
    if bytes[index] == b'\''
        && let Some(end) = char_literal_end(source, index)
    {
        code.push_str("''");
        return Some(end);
    }
    None
}

fn consume_raw_string(bytes: &[u8], index: usize, code: &mut String) -> Option<usize> {
    let raw_r = if bytes[index] == b'r' {
        index
    } else if bytes[index] == b'b' && bytes.get(index + 1) == Some(&b'r') {
        index + 1
    } else {
        return None;
    };
    let mut quote = raw_r + 1;
    while bytes.get(quote) == Some(&b'#') {
        quote += 1;
    }
    if bytes.get(quote) != Some(&b'"') {
        return None;
    }
    let hashes = quote - raw_r - 1;
    code.push_str("r\"\"");
    let mut cursor = quote + 1;
    while cursor < bytes.len() {
        if bytes[cursor] == b'"'
            && (0..hashes).all(|offset| bytes.get(cursor + 1 + offset) == Some(&b'#'))
        {
            return Some(cursor + 1 + hashes);
        }
        cursor += 1;
    }
    Some(cursor)
}

fn consume_quoted_string(bytes: &[u8], start: usize, code: &mut String) -> usize {
    code.push_str("\"\"");
    let mut index = start + 1;
    let mut escaped = false;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            break;
        }
    }
    index
}

pub fn source_code_only(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut code = String::with_capacity(bytes.len());
    let mut index = 0;
    let mut block_depth = 0_u32;

    while index < bytes.len() {
        if block_depth > 0 {
            index = step_block_comment(bytes, index, &mut block_depth);
        } else if bytes.get(index..index + 2) == Some(b"//") {
            code.push('\n');
            index = consume_line_comment(bytes, index);
        } else if bytes.get(index..index + 2) == Some(b"/*") {
            code.push(' ');
            block_depth = 1;
            index += 2;
        } else if let Some(end) = consume_char_literal(source, bytes, index, &mut code)
            .or_else(|| consume_raw_string(bytes, index, &mut code))
        {
            index = end;
        } else if bytes[index] == b'"' {
            index = consume_quoted_string(bytes, index, &mut code);
        } else {
            code.push(if bytes[index].is_ascii() {
                char::from(bytes[index])
            } else {
                ' '
            });
            index += 1;
        }
    }
    code
}

pub fn compact_code(source: &str) -> String {
    source_code_only(source)
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub struct PublicMethodSignature {
    owner: String,
    name: String,
    signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RustToken {
    pub text: String,
    pub start: usize,
}

pub fn rust_tokens(code: &str) -> Vec<RustToken> {
    let bytes = code.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_whitespace() || matches!(byte, b'\'' | b'"') {
            index += 1;
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            tokens.push(RustToken {
                text: code[start..index].to_owned(),
                start,
            });
            continue;
        }
        tokens.push(RustToken {
            text: char::from(byte).to_string(),
            start: index,
        });
        index += 1;
    }
    tokens
}

pub fn function_token_after_public(tokens: &[RustToken], public: usize) -> Option<usize> {
    let mut index = public + 1;
    while let Some(token) = tokens.get(index) {
        match token.text.as_str() {
            "fn" => return Some(index),
            "async" | "const" | "unsafe" | "safe" | "extern" | "default" => index += 1,
            _ => return None,
        }
    }
    None
}

pub fn trait_token_after_public(tokens: &[RustToken], public: usize) -> Option<usize> {
    let mut index = public + 1;
    while let Some(token) = tokens.get(index) {
        match token.text.as_str() {
            "trait" => return Some(index),
            "unsafe" | "auto" => index += 1,
            _ => return None,
        }
    }
    None
}

pub fn method_from_function_token(
    code: &str,
    tokens: &[RustToken],
    function: usize,
    owner: &str,
) -> Option<PublicMethodSignature> {
    let name = tokens.get(function + 1)?;
    if !name
        .text
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && !name.text.starts_with('_')
    {
        return None;
    }
    let mut paren_depth = 0_i32;
    let mut bracket_depth = 0_i32;
    let mut angle_depth = 0_i32;
    let mut end = code.len();
    for token in &tokens[function + 2..] {
        match token.text.as_str() {
            "(" => paren_depth += 1,
            ")" => paren_depth -= 1,
            "[" => bracket_depth += 1,
            "]" => bracket_depth -= 1,
            "<" => angle_depth += 1,
            ">" if angle_depth > 0 => angle_depth -= 1,
            "{" | ";" if paren_depth == 0 && bracket_depth == 0 && angle_depth == 0 => {
                end = token.start;
                break;
            }
            _ => {}
        }
    }
    Some(PublicMethodSignature {
        owner: owner.to_owned(),
        name: name.text.clone(),
        signature: compact_code(&code[tokens[function].start..end]),
    })
}

fn trait_body_open_brace(tokens: &[RustToken], start: usize) -> Option<usize> {
    let mut paren_depth = 0_i32;
    let mut bracket_depth = 0_i32;
    let mut angle_depth = 0_i32;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        match token.text.as_str() {
            "(" => paren_depth += 1,
            ")" => paren_depth -= 1,
            "[" => bracket_depth += 1,
            "]" => bracket_depth -= 1,
            "<" => angle_depth += 1,
            ">" if angle_depth > 0 => angle_depth -= 1,
            "{" if paren_depth == 0 && bracket_depth == 0 && angle_depth == 0 => {
                return Some(index);
            }
            _ => {}
        }
    }
    None
}

fn collect_trait_body_methods(
    code: &str,
    tokens: &[RustToken],
    open: usize,
    owner: &str,
    methods: &mut Vec<PublicMethodSignature>,
) {
    let mut depth = 0_i32;
    for (index, token) in tokens.iter().enumerate().skip(open + 1) {
        match token.text.as_str() {
            "{" => depth += 1,
            "}" if depth == 0 => break,
            "}" => depth -= 1,
            "fn" if depth == 0 => {
                if let Some(method) = method_from_function_token(code, tokens, index, owner) {
                    methods.push(method);
                }
            }
            _ => {}
        }
    }
}

pub fn public_trait_methods(code: &str, tokens: &[RustToken]) -> Vec<PublicMethodSignature> {
    let mut methods = Vec::new();
    for (public, token) in tokens.iter().enumerate() {
        if token.text != "pub" {
            continue;
        }
        let Some(trait_token) = trait_token_after_public(tokens, public) else {
            continue;
        };
        let Some(name) = tokens.get(trait_token + 1) else {
            continue;
        };
        let Some(open) = trait_body_open_brace(tokens, trait_token + 2) else {
            continue;
        };
        collect_trait_body_methods(
            code,
            tokens,
            open,
            &format!("trait {}", name.text),
            &mut methods,
        );
    }
    methods
}

pub fn public_method_signatures(source: &str) -> Vec<PublicMethodSignature> {
    let code = source_code_only(source);
    let tokens = rust_tokens(&code);
    let mut methods = Vec::new();
    for (public, token) in tokens.iter().enumerate() {
        if token.text != "pub" {
            continue;
        }
        if let Some(function) = function_token_after_public(&tokens, public)
            && let Some(method) =
                method_from_function_token(&code, &tokens, function, "inherent/free")
        {
            methods.push(method);
        }
    }
    methods.extend(public_trait_methods(&code, &tokens));
    methods
}

pub fn validate_public_method_surface(surface: &str, source: &str) -> Vec<String> {
    let expected_documents: &[&str] = match surface {
        "host.rs" => &["replace_document", "replace_document_with_profile"],
        "dioxus.rs" | "leptos.rs" => &["set_document"],
        _ => &[],
    };
    let methods = public_method_signatures(source);
    let mut violations = Vec::new();
    let mut document_methods: Vec<&str> = methods
        .iter()
        .filter(|method| method.signature.contains("TerminalDocument"))
        .map(|method| method.name.as_str())
        .collect();
    document_methods.sort_unstable();
    let mut expected = expected_documents.to_vec();
    expected.sort_unstable();
    if document_methods != expected {
        violations.push(format!(
            "{surface} TerminalDocument methods changed: {document_methods:?}"
        ));
    }

    for method in methods {
        let accepts_buffer = method.signature.contains("OptimizedBuffer");
        let accepts_pool = method.signature.contains("GraphemePool");
        let accepts_document = method.signature.contains("TerminalDocument");
        let command_only_exception = surface == "mod.rs"
            && method.owner == "trait FrameworkAdapter"
            && method.name == "render_to_buffer";
        if accepts_buffer && !accepts_pool && !command_only_exception {
            violations.push(format!(
                "{surface} {}::{} accepts OptimizedBuffer without GraphemePool",
                method.owner, method.name
            ));
        }
        if accepts_document && !expected_documents.contains(&method.name.as_str()) {
            violations.push(format!(
                "{surface}::{} is an unapproved TerminalDocument method",
                method.name
            ));
        }
        if accepts_document && accepts_buffer && !accepts_pool {
            violations.push(format!(
                "{surface}::{} combines TerminalDocument and a pool-free buffer",
                method.name
            ));
        }
    }
    violations
}

pub fn validate_profile_scoped_fallback(source: &str) -> Vec<String> {
    let mut violations = Vec::new();
    let region = match required_between(
        before_unit_tests(source),
        "fn place_cluster(",
        "#[allow(clippy::too_many_arguments)]",
    ) {
        Ok(region) => region,
        Err(error) => {
            violations.push(error.to_string());
            return violations;
        }
    };
    let code = compact_code(region);
    let width_preserving_blank = "letSome(id)=idelse{place_blank_span(buffer,pool,col,row,width.max(1),fg,bg,attrs);return;}";
    let routed_try_intern = code.contains("ifcrate::unicode::has_active_width_profile(){")
        && code.contains("pool.as_deref_mut().map_or_else(")
        && code.contains("grapheme_pool::try_intern_default_with_width(grapheme,width)")
        && code.contains("pool.try_intern_with_width(grapheme,width)");
    if !routed_try_intern {
        violations.push(
            "profile-scoped drawing no longer routes caller/default pools through fallible interning"
                .to_owned(),
        );
    }
    if !code.contains(width_preserving_blank) {
        violations.push(
            "failed profile-scoped interning no longer writes width.max(1) blank span".to_owned(),
        );
    }
    violations
}

pub fn framework_mod_production(source: &str) -> Result<String, io::Error> {
    let test_start = source
        .find("#[cfg(all(test, any(feature = \"framework-leptos\"")
        .ok_or_else(|| test_error("framework adapter-test boundary is missing"))?;
    let resume = source
        .find("/// Reactive state primitive shared by all adapters.")
        .ok_or_else(|| test_error("framework production resume marker is missing"))?;
    Ok(format!("{}\n{}", &source[..test_start], &source[resume..]))
}

pub fn before_unit_tests(source: &str) -> &str {
    source
        .split_once("\n#[cfg(test)]")
        .map_or(source, |(production, _)| production)
}

pub fn assert_function_type<T>(_: T) {}
