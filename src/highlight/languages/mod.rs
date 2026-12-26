pub mod diff;
/// Tokenizer for JavaScript and TypeScript, with or without JSX tags.
pub mod javascript;
/// Tokenizer for JSON, with the line and block comments of JSONC and JSON5.
pub mod json;
/// Tokenizer for Markdown.
pub mod markdown;
/// Tokenizer for Python.
pub mod python;
/// Tokenizer for Rust.
pub mod rust;
pub mod shell;
/// Tokenizer for TOML.
pub mod toml;
/// Zero-dependency linear-time universal lexical fallback tokenizer (`auto`).
pub mod universal;
pub mod yaml;

#[cfg(test)]
mod tests;
