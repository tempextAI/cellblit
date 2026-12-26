use super::*;

#[test]
fn object_format_rejects_an_unknown_name() {
    assert_eq!(
        object_hex_len("sha512"),
        Err(ReviewSourceError::UnsupportedObjectFormat(
            "sha512".to_owned()
        ))
    );
}

#[test]
fn object_identity_rejects_uppercase_hex() {
    assert_eq!(
        validate_object_id("A", 1),
        Err(ReviewSourceError::InvalidMetadata("object identity"))
    );
}

#[test]
fn git_text_line_rejects_a_missing_terminator() {
    assert_eq!(
        git_text_line(b"line", "line terminator"),
        Err(ReviewSourceError::InvalidMetadata("line terminator"))
    );
}

#[cfg(unix)]
#[test]
fn git_output_path_rejects_a_missing_terminator() {
    assert_eq!(
        git_output_path(b"repository"),
        Err(ReviewSourceError::InvalidMetadata("toplevel terminator"))
    );
}

#[test]
fn quoted_path_rejects_a_missing_opening_quote() {
    assert_eq!(
        take_quoted("path"),
        Err(ReviewSourceError::Parse("quoted path start".to_owned()))
    );
}

#[test]
fn octal_digit_rejects_a_non_octal_byte() {
    assert_eq!(
        octal_digit(Some(&b'8')),
        Err(ReviewSourceError::Parse("octal escape".to_owned()))
    );
}

#[test]
fn dequote_path_rejects_a_missing_quote_pair() {
    assert_eq!(
        dequote_git_path("path"),
        Err(ReviewSourceError::Parse("quoted git path".to_owned()))
    );
}

#[test]
fn diff_side_rejects_a_missing_prefix() {
    assert_eq!(
        strip_diff_side("path"),
        Err(ReviewSourceError::Parse("git path side prefix".to_owned()))
    );
}

/// RAII guard that removes every temporary path it owns, including
/// external symlinks created inside the base directory.
pub struct TempRepo {
    base: PathBuf,
}
impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}
impl TempRepo {
    fn new(tag: &str) -> Result<Self, ReviewSourceError> {
        let base = std::env::temp_dir().join(format!("prs-v1-{}-{}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base)?;
        // `/var` is a symlink on macOS; the adapter only accepts an
        // already canonical root spelling.
        Ok(Self {
            base: base.canonicalize()?,
        })
    }
    fn repo(&self) -> PathBuf {
        self.base.join("repo")
    }
}
