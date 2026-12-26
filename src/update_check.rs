//! Client- and distribution-side update verification for `cellblit`.
//!
//! This module implements a zero-dependency, fail-closed update checker that
//! compares the running crate version against three supported release sources:
//!
//! 1. Canonical release manifest JSON (`schema = "tempext.update-manifest/1"`)
//!    published alongside GitHub Release archives (`update-manifest.json`).
//! 2. GitHub Releases API JSON (`/releases/latest`).
//! 3. Private `tempext` Cargo sparse-index JSONL (resolved from
//!    `OPENTUI_TEMPEXT_INDEX` or `~/.cargo/config.toml` at runtime, never from
//!    hardcoded hostnames).
//!
//! No network call happens unless the caller explicitly invokes
//! [`check_for_updates`]. Plain `http://` URLs are rejected by default, and
//! every file or HTTP response is bounded to [`MAX_UPDATE_PAYLOAD_BYTES`].

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::fmt::{self, Write as _};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Canonical schema identifier for `update-manifest.json` release assets.
pub const UPDATE_MANIFEST_SCHEMA: &str = "tempext.update-manifest/1";

/// Default published GitHub Release update manifest URL.
pub const DEFAULT_UPDATE_MANIFEST_URL: &str =
    "https://github.com/tempextAI/cellblit/releases/latest/download/update-manifest.json";

/// Default GitHub Releases API endpoint for the latest published release.
pub const DEFAULT_GITHUB_RELEASE_API_URL: &str =
    "https://api.github.com/repos/tempextAI/cellblit/releases/latest";

/// Hard upper bound (1 MiB) on any manifest or index payload read from disk or network.
pub const MAX_UPDATE_PAYLOAD_BYTES: usize = 1024 * 1024;

/// Default network request timeout in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 5;

/// Maximum permitted network request timeout in seconds.
pub const MAX_TIMEOUT_SECS: u64 = 30;

/// Errors produced when parsing versions, loading manifests, or querying update endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UpdateCheckError {
    /// A version string did not conform to `MAJOR.MINOR.PATCH[-PRERELEASE]`.
    InvalidVersion(String),
    /// The remote or local payload was malformed or violated schema requirements.
    InvalidPayload(String),
    /// A remote URL used an unsupported or unencrypted scheme.
    InsecureUrl(String),
    /// Reading a local manifest file failed or exceeded [`MAX_UPDATE_PAYLOAD_BYTES`].
    Io(String),
    /// Fetching a remote update document failed.
    Network(String),
    /// Required configuration (such as a private registry index) was missing.
    Configuration(String),
}

impl fmt::Display for UpdateCheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidVersion(msg) => write!(f, "invalid semantic version: {msg}"),
            Self::InvalidPayload(msg) => write!(f, "invalid update payload: {msg}"),
            Self::InsecureUrl(msg) => write!(f, "insecure update URL refused: {msg}"),
            Self::Io(msg) => write!(f, "update manifest I/O error: {msg}"),
            Self::Network(msg) => write!(f, "update check network error: {msg}"),
            Self::Configuration(msg) => write!(f, "update check configuration error: {msg}"),
        }
    }
}

impl std::error::Error for UpdateCheckError {}

/// Parsed semantic version (`MAJOR.MINOR.PATCH[-PRERELEASE]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    /// Parse a version string with an optional leading `v` and optional `-prerelease`
    /// or `+build` metadata suffix (build metadata is ignored during precedence).
    ///
    /// # Errors
    ///
    /// Returns [`UpdateCheckError::InvalidVersion`] if the string is not a valid
    /// three-part semantic version.
    pub fn parse(raw: &str) -> Result<Self, UpdateCheckError> {
        let trimmed = raw.trim();
        let without_v = trimmed.strip_prefix('v').unwrap_or(trimmed);
        if without_v.is_empty() {
            return Err(UpdateCheckError::InvalidVersion(raw.to_owned()));
        }
        let without_build = without_v.split('+').next().unwrap_or(without_v);
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) => {
                if p.is_empty()
                    || p.split('.').any(|part| {
                        part.is_empty()
                            || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    })
                {
                    return Err(UpdateCheckError::InvalidVersion(raw.to_owned()));
                }
                (c, Some(p.to_owned()))
            }
            None => (without_build, None),
        };

        let mut parts = core.split('.');
        let major_s = parts
            .next()
            .ok_or_else(|| UpdateCheckError::InvalidVersion(raw.to_owned()))?;
        let minor_s = parts
            .next()
            .ok_or_else(|| UpdateCheckError::InvalidVersion(raw.to_owned()))?;
        let patch_s = parts
            .next()
            .ok_or_else(|| UpdateCheckError::InvalidVersion(raw.to_owned()))?;
        if parts.next().is_some() {
            return Err(UpdateCheckError::InvalidVersion(raw.to_owned()));
        }

        let parse_u64 = |s: &str| -> Result<u64, UpdateCheckError> {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                return Err(UpdateCheckError::InvalidVersion(raw.to_owned()));
            }
            s.parse::<u64>()
                .map_err(|_| UpdateCheckError::InvalidVersion(raw.to_owned()))
        };

        Ok(Self {
            major: parse_u64(major_s)?,
            minor: parse_u64(minor_s)?,
            patch: parse_u64(patch_s)?,
            pre,
        })
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(ref pre) = self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut a_parts = a.split('.');
    let mut b_parts = b.split('.');
    loop {
        match (a_parts.next(), b_parts.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(pa), Some(pb)) => {
                let ord = match (pa.parse::<u64>(), pb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => pa.cmp(pb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Return the compiled version of `cellblit`.
#[must_use]
pub fn current_crate_version() -> SemVer {
    SemVer::parse(env!("CARGO_PKG_VERSION")).unwrap_or(SemVer {
        major: 0,
        minor: 0,
        patch: 0,
        pre: None,
    })
}

/// Supported update data formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateChannel {
    /// Canonical `tempext.update-manifest/1` release JSON asset.
    #[default]
    UpdateManifest,
    /// GitHub Releases REST API (`/releases/latest`) JSON payload.
    GitHubRelease,
    /// Cargo sparse-index JSONL (such as a private `tempext` Cargo registry).
    CargoSparseIndex,
}

impl UpdateChannel {
    /// Parse a CLI or environment channel name (`manifest`, `github`, `tempext`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "manifest" | "update-manifest" => Some(Self::UpdateManifest),
            "github" | "github-release" => Some(Self::GitHubRelease),
            "tempext" | "registry" | "sparse" => Some(Self::CargoSparseIndex),
            _ => None,
        }
    }

    /// Stable machine-readable channel identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UpdateManifest => "manifest",
            Self::GitHubRelease => "github",
            Self::CargoSparseIndex => "tempext",
        }
    }
}

/// Where the update checker loads its payload from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateSource {
    /// Remote HTTPS endpoint (or HTTP only when `allow_insecure_http` is set).
    Url(String),
    /// Local UTF-8 file path (offline fixtures or air-gapped mirrors).
    File(PathBuf),
    /// Pre-loaded payload in memory.
    Payload(String),
}

impl UpdateSource {
    fn describe(&self) -> String {
        match self {
            Self::Url(u) => u.clone(),
            Self::File(p) => p.display().to_string(),
            Self::Payload(_) => "<inline-payload>".to_owned(),
        }
    }
}

/// Comparison result between current and latest versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    /// Running version equals the latest published release.
    UpToDate,
    /// A newer release is available.
    UpdateAvailable,
    /// Running version is newer than the latest published release (unreleased build).
    AheadOfRelease,
}

impl UpdateStatus {
    /// Machine-readable status string emitted in JSON reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UpToDate => "up_to_date",
            Self::UpdateAvailable => "update_available",
            Self::AheadOfRelease => "ahead_of_release",
        }
    }
}

/// One downloadable artifact listed in an [`UpdateManifest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateAsset {
    pub name: String,
    pub target: Option<String>,
    pub sha256: String,
    pub url: String,
}

/// Parsed release metadata returned by any supported update channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateManifest {
    pub schema: String,
    pub package: String,
    pub version: SemVer,
    pub tag: String,
    pub published_at: Option<String>,
    pub release_url: Option<String>,
    pub changelog_url: Option<String>,
    pub min_rust_version: Option<String>,
    pub assets: Vec<UpdateAsset>,
}

/// Configuration for [`check_for_updates`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCheckConfig {
    pub package: String,
    pub current_version: SemVer,
    pub channel: UpdateChannel,
    pub source: UpdateSource,
    pub timeout: Duration,
    pub ca_bundle: Option<PathBuf>,
    pub allow_insecure_http: bool,
    pub http_client: Option<PathBuf>,
}

impl Default for UpdateCheckConfig {
    fn default() -> Self {
        Self {
            package: env!("CARGO_PKG_NAME").to_owned(),
            current_version: current_crate_version(),
            channel: UpdateChannel::UpdateManifest,
            source: UpdateSource::Url(DEFAULT_UPDATE_MANIFEST_URL.to_owned()),
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            ca_bundle: None,
            allow_insecure_http: false,
            http_client: None,
        }
    }
}

/// Structured result of an update check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCheckReport {
    pub package: String,
    pub current: SemVer,
    pub latest: SemVer,
    pub tag: String,
    pub status: UpdateStatus,
    pub channel: UpdateChannel,
    pub source: String,
    pub published_at: Option<String>,
    pub release_url: Option<String>,
    pub changelog_url: Option<String>,
    pub assets: Vec<UpdateAsset>,
}

impl UpdateCheckReport {
    /// Format a plain-English terminal summary with upgrade guidance.
    #[must_use]
    pub fn to_human_summary(&self) -> String {
        let mut out = String::new();
        let headline = match self.status {
            UpdateStatus::UpToDate => {
                format!("{} {} is up to date.", self.package, self.current)
            }
            UpdateStatus::UpdateAvailable => {
                format!(
                    "Update available for {}: {} -> {} (tag {})",
                    self.package, self.current, self.latest, self.tag
                )
            }
            UpdateStatus::AheadOfRelease => {
                format!(
                    "{} {} is ahead of latest published release {} (tag {}).",
                    self.package, self.current, self.latest, self.tag
                )
            }
        };
        let _ = writeln!(out, "{headline}");
        let _ = writeln!(out, "  Channel: {}", self.channel.as_str());
        let _ = writeln!(out, "  Source:  {}", self.source);
        if let Some(ref published) = self.published_at {
            let _ = writeln!(out, "  Date:    {published}");
        }
        if let Some(ref url) = self.release_url {
            let _ = writeln!(out, "  Release: {url}");
        }
        if let Some(ref url) = self.changelog_url {
            let _ = writeln!(out, "  Changes: {url}");
        }
        if self.status == UpdateStatus::UpdateAvailable {
            let _ = writeln!(
                out,
                "  Upgrade: cargo add {}@={}",
                self.package, self.latest
            );
        }
        out
    }

    /// Serialize this report to deterministic compact JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(384);
        out.push('{');
        push_kv_str(&mut out, "schema", "tempext.update-check-report/1", false);
        push_kv_str(&mut out, "package", &self.package, true);
        push_kv_str(&mut out, "current", &self.current.to_string(), true);
        push_kv_str(&mut out, "latest", &self.latest.to_string(), true);
        push_kv_str(&mut out, "tag", &self.tag, true);
        push_kv_str(&mut out, "status", self.status.as_str(), true);
        push_kv_str(&mut out, "channel", self.channel.as_str(), true);
        push_kv_str(&mut out, "source", &self.source, true);
        push_kv_opt_str(&mut out, "published_at", self.published_at.as_deref());
        push_kv_opt_str(&mut out, "release_url", self.release_url.as_deref());
        push_kv_opt_str(&mut out, "changelog_url", self.changelog_url.as_deref());
        out.push_str(",\"assets\":[");
        for (idx, asset) in self.assets.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push('{');
            push_kv_str(&mut out, "name", &asset.name, false);
            push_kv_opt_str(&mut out, "target", asset.target.as_deref());
            push_kv_str(&mut out, "sha256", &asset.sha256, true);
            push_kv_str(&mut out, "url", &asset.url, true);
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

/// Resolve an [`UpdateCheckConfig`] from optional CLI overrides and environment
/// variables (`OPENTUI_UPDATE_MANIFEST`, `OPENTUI_UPDATE_CHANNEL`,
/// `OPENTUI_TEMPEXT_INDEX`, `OPENTUI_TEMPEXT_CAINFO`).
///
/// # Errors
///
/// Returns [`UpdateCheckError::Configuration`] when an unknown channel is
/// requested or when the `tempext` channel has no configured index URL.
pub fn resolve_update_config(
    manifest_override: Option<&str>,
    channel_override: Option<&str>,
) -> Result<UpdateCheckConfig, UpdateCheckError> {
    let mut cfg = UpdateCheckConfig::default();

    let channel_raw = channel_override
        .map(str::to_owned)
        .or_else(|| std::env::var("OPENTUI_UPDATE_CHANNEL").ok());
    if let Some(ref raw) = channel_raw {
        cfg.channel = UpdateChannel::parse(raw).ok_or_else(|| {
            UpdateCheckError::Configuration(format!(
                "unknown update channel '{raw}' (expected manifest, github, or tempext)"
            ))
        })?;
    }

    let manifest_raw = manifest_override
        .map(str::to_owned)
        .or_else(|| std::env::var("OPENTUI_UPDATE_MANIFEST").ok());
    if let Some(raw) = manifest_raw {
        cfg.source = source_from_spec(&raw);
        if cfg.channel == UpdateChannel::CargoSparseIndex {
            cfg.ca_bundle = discover_tempext_ca_bundle();
        }
        return Ok(cfg);
    }

    match cfg.channel {
        UpdateChannel::UpdateManifest => {
            cfg.source = UpdateSource::Url(DEFAULT_UPDATE_MANIFEST_URL.to_owned());
        }
        UpdateChannel::GitHubRelease => {
            cfg.source = UpdateSource::Url(DEFAULT_GITHUB_RELEASE_API_URL.to_owned());
        }
        UpdateChannel::CargoSparseIndex => {
            let (index_base, ca_bundle) = discover_tempext_registry()?;
            let sparse_path = sparse_index_relative_path(&cfg.package);
            let trimmed = index_base
                .strip_prefix("sparse+")
                .unwrap_or(&index_base)
                .trim_end_matches('/');
            cfg.source = UpdateSource::Url(format!("{trimmed}/{sparse_path}"));
            cfg.ca_bundle = ca_bundle;
        }
    }

    Ok(cfg)
}

fn source_from_spec(raw: &str) -> UpdateSource {
    let trimmed = raw.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        UpdateSource::Url(trimmed.to_owned())
    } else if let Some(path) = trimmed.strip_prefix("file://") {
        UpdateSource::File(PathBuf::from(path))
    } else {
        UpdateSource::File(PathBuf::from(trimmed))
    }
}

fn sparse_index_relative_path(package: &str) -> String {
    let lower = package.to_ascii_lowercase();
    match lower.len() {
        1 => format!("1/{lower}"),
        2 => format!("2/{lower}"),
        3 => format!("3/{}/{lower}", &lower[..1]),
        _ => format!("{}/{}/{lower}", &lower[..2], &lower[2..4]),
    }
}

fn discover_tempext_ca_bundle() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("OPENTUI_TEMPEXT_CAINFO") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    read_cargo_config_tempext().1
}

fn discover_tempext_registry() -> Result<(String, Option<PathBuf>), UpdateCheckError> {
    let (cfg_index, cfg_ca) = read_cargo_config_tempext();
    let index = std::env::var("OPENTUI_TEMPEXT_INDEX")
        .ok()
        .or(cfg_index)
        .ok_or_else(|| {
            UpdateCheckError::Configuration(
                "no tempext registry index configured (set OPENTUI_TEMPEXT_INDEX or [registries.tempext] in ~/.cargo/config.toml)".to_owned(),
            )
        })?;
    let ca = std::env::var("OPENTUI_TEMPEXT_CAINFO")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or(cfg_ca);
    Ok((index, ca))
}

fn read_cargo_config_tempext() -> (Option<String>, Option<PathBuf>) {
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")));
    let Some(home) = cargo_home else {
        return (None, None);
    };
    let config_path = home.join("config.toml");
    let Ok(text) = read_bounded_file(&config_path) else {
        return (None, None);
    };

    let mut section = String::new();
    let mut index = None;
    let mut cainfo = None;
    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            line[1..line.len() - 1].trim().clone_into(&mut section);
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            let k = key.trim();
            let v = val.trim().trim_matches('"').trim_matches('\'');
            if section == "registries.tempext" && k == "index" && !v.is_empty() {
                index = Some(v.to_owned());
            } else if section == "http" && k == "cainfo" && !v.is_empty() {
                let path = PathBuf::from(v);
                if path.is_file() {
                    cainfo = Some(path);
                }
            }
        }
    }
    (index, cainfo)
}

/// Run an update check using `config` and return a structured report.
///
/// # Errors
///
/// Returns an [`UpdateCheckError`] on insecure URLs, I/O or network failure,
/// oversized payloads, or malformed release metadata.
pub fn check_for_updates(
    config: &UpdateCheckConfig,
) -> Result<UpdateCheckReport, UpdateCheckError> {
    let raw = match &config.source {
        UpdateSource::Payload(text) => {
            if text.len() > MAX_UPDATE_PAYLOAD_BYTES {
                return Err(UpdateCheckError::InvalidPayload(format!(
                    "payload exceeds {MAX_UPDATE_PAYLOAD_BYTES} bytes"
                )));
            }
            text.clone()
        }
        UpdateSource::File(path) => read_bounded_file(path)?,
        UpdateSource::Url(url) => fetch_bounded_url(url, config)?,
    };

    let manifest = match config.channel {
        UpdateChannel::UpdateManifest => parse_update_manifest_json(&raw)?,
        UpdateChannel::GitHubRelease => parse_github_release_json(&raw)?,
        UpdateChannel::CargoSparseIndex => parse_cargo_sparse_index_jsonl(&raw, &config.package)?,
    };

    let status = match config.current_version.cmp(&manifest.version) {
        Ordering::Less => UpdateStatus::UpdateAvailable,
        Ordering::Equal => UpdateStatus::UpToDate,
        Ordering::Greater => UpdateStatus::AheadOfRelease,
    };

    Ok(UpdateCheckReport {
        package: if manifest.package.is_empty() {
            config.package.clone()
        } else {
            manifest.package
        },
        current: config.current_version.clone(),
        latest: manifest.version,
        tag: manifest.tag,
        status,
        channel: config.channel,
        source: config.source.describe(),
        published_at: manifest.published_at,
        release_url: manifest.release_url,
        changelog_url: manifest.changelog_url,
        assets: manifest.assets,
    })
}

fn read_bounded_file(path: &Path) -> Result<String, UpdateCheckError> {
    let meta = fs::metadata(path)
        .map_err(|err| UpdateCheckError::Io(format!("{}: {err}", path.display())))?;
    if !meta.is_file() {
        return Err(UpdateCheckError::Io(format!(
            "{}: not a regular file",
            path.display()
        )));
    }
    if meta.len() > MAX_UPDATE_PAYLOAD_BYTES as u64 {
        return Err(UpdateCheckError::Io(format!(
            "{}: file exceeds {MAX_UPDATE_PAYLOAD_BYTES} bytes",
            path.display()
        )));
    }
    let file = File::open(path)
        .map_err(|err| UpdateCheckError::Io(format!("{}: {err}", path.display())))?;
    let mut bytes = Vec::new();
    file.take((MAX_UPDATE_PAYLOAD_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|err| UpdateCheckError::Io(format!("{}: {err}", path.display())))?;
    if bytes.len() > MAX_UPDATE_PAYLOAD_BYTES {
        return Err(UpdateCheckError::Io(format!(
            "{}: file exceeds {MAX_UPDATE_PAYLOAD_BYTES} bytes",
            path.display()
        )));
    }
    String::from_utf8(bytes)
        .map_err(|err| UpdateCheckError::InvalidPayload(format!("non-UTF-8 file: {err}")))
}

fn resolve_http_client(explicit: Option<&Path>) -> Result<PathBuf, UpdateCheckError> {
    if let Some(path) = explicit {
        return if path.is_file() {
            Ok(path.to_path_buf())
        } else {
            Err(UpdateCheckError::Network(format!(
                "configured HTTP client is not a regular file: {}",
                path.display()
            )))
        };
    }

    #[cfg(windows)]
    const SYSTEM_CANDIDATES: &[&str] = &[r"C:\Windows\System32\curl.exe"];
    #[cfg(not(windows))]
    const SYSTEM_CANDIDATES: &[&str] = &[
        "/usr/bin/curl",
        "/usr/local/bin/curl",
        "/opt/homebrew/bin/curl",
    ];

    for candidate in SYSTEM_CANDIDATES {
        let path = Path::new(candidate);
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
    }

    #[cfg(windows)]
    const BIN_NAME: &str = "curl.exe";
    #[cfg(not(windows))]
    const BIN_NAME: &str = "curl";

    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let candidate = dir.join(BIN_NAME);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    Err(UpdateCheckError::Network(format!(
        "could not locate {BIN_NAME} in system paths or PATH"
    )))
}

fn fetch_bounded_url(url: &str, config: &UpdateCheckConfig) -> Result<String, UpdateCheckError> {
    let trimmed = url.trim();
    if trimmed.starts_with("https://") {
        // Allowed.
    } else if trimmed.starts_with("http://") {
        let is_loopback = trimmed.starts_with("http://127.0.0.1")
            || trimmed.starts_with("http://localhost")
            || trimmed.starts_with("http://[::1]");
        if !(config.allow_insecure_http && is_loopback) {
            return Err(UpdateCheckError::InsecureUrl(trimmed.to_owned()));
        }
    } else {
        return Err(UpdateCheckError::InsecureUrl(trimmed.to_owned()));
    }

    let timeout_secs = config.timeout.as_secs().clamp(1, MAX_TIMEOUT_SECS);
    let proto_arg = if config.allow_insecure_http {
        "=http,https"
    } else {
        "=https"
    };

    let http_client = resolve_http_client(config.http_client.as_deref())?;
    let mut cmd = Command::new(&http_client);
    cmd.stdin(Stdio::null());
    cmd.args([
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--max-redirs",
        "5",
        "--max-time",
        &timeout_secs.to_string(),
        "--max-filesize",
        &MAX_UPDATE_PAYLOAD_BYTES.to_string(),
        "--proto",
        proto_arg,
        "--header",
        "Accept: application/vnd.github+json, application/json;q=0.9, */*;q=0.1",
        "--user-agent",
        &format!("cellblit/{}", config.current_version),
    ]);
    if let Some(ref ca) = config.ca_bundle {
        cmd.arg("--cacert").arg(ca);
    }
    cmd.arg("--").arg(trimmed);

    let output = cmd
        .output()
        .map_err(|err| UpdateCheckError::Network(format!("failed to execute curl: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(UpdateCheckError::Network(if stderr.is_empty() {
            format!("curl exited with {}", output.status)
        } else {
            stderr
        }));
    }
    if output.stdout.len() > MAX_UPDATE_PAYLOAD_BYTES {
        return Err(UpdateCheckError::InvalidPayload(format!(
            "response exceeds {MAX_UPDATE_PAYLOAD_BYTES} bytes"
        )));
    }
    String::from_utf8(output.stdout)
        .map_err(|err| UpdateCheckError::InvalidPayload(format!("non-UTF-8 response: {err}")))
}

/// Parse a canonical `tempext.update-manifest/1` JSON document.
///
/// # Errors
///
/// Returns [`UpdateCheckError::InvalidPayload`] or
/// [`UpdateCheckError::InvalidVersion`] if the document is malformed or does
/// not match [`UPDATE_MANIFEST_SCHEMA`].
pub fn parse_update_manifest_json(raw: &str) -> Result<UpdateManifest, UpdateCheckError> {
    let root = JsonParser::new(raw).parse_root()?;
    let obj = root
        .as_object()
        .ok_or_else(|| UpdateCheckError::InvalidPayload("expected top-level JSON object".into()))?;

    let schema = req_str(obj, "schema")?;
    if schema != UPDATE_MANIFEST_SCHEMA {
        return Err(UpdateCheckError::InvalidPayload(format!(
            "unsupported manifest schema '{schema}' (expected '{UPDATE_MANIFEST_SCHEMA}')"
        )));
    }
    let package = req_str(obj, "package")?;
    let version = SemVer::parse(&req_str(obj, "version")?)?;
    let tag = opt_str(obj, "tag").unwrap_or_else(|| format!("v{version}"));
    let published_at = opt_str(obj, "published_at");
    let release_url = opt_str(obj, "release_url");
    let changelog_url = opt_str(obj, "changelog_url");
    let min_rust_version = opt_str(obj, "min_rust_version");

    let mut assets = Vec::new();
    if let Some(arr) = find_key(obj, "assets").and_then(JsonValue::as_array) {
        for item in arr {
            let aobj = item.as_object().ok_or_else(|| {
                UpdateCheckError::InvalidPayload("asset entry must be a JSON object".into())
            })?;
            assets.push(UpdateAsset {
                name: req_str(aobj, "name")?,
                target: opt_str(aobj, "target"),
                sha256: req_str(aobj, "sha256")?,
                url: req_str(aobj, "url")?,
            });
        }
    }

    Ok(UpdateManifest {
        schema,
        package,
        version,
        tag,
        published_at,
        release_url,
        changelog_url,
        min_rust_version,
        assets,
    })
}

/// Parse a GitHub Releases REST API JSON payload (`/releases/latest`).
///
/// # Errors
///
/// Returns an error if the JSON is malformed, represents a draft release, or
/// carries a non-SemVer `tag_name`.
pub fn parse_github_release_json(raw: &str) -> Result<UpdateManifest, UpdateCheckError> {
    let root = JsonParser::new(raw).parse_root()?;
    let obj = root
        .as_object()
        .ok_or_else(|| UpdateCheckError::InvalidPayload("expected top-level JSON object".into()))?;

    if find_key(obj, "draft").and_then(JsonValue::as_bool) == Some(true) {
        return Err(UpdateCheckError::InvalidPayload(
            "draft GitHub release is not a published release".into(),
        ));
    }

    let tag = req_str(obj, "tag_name")?;
    let version = SemVer::parse(&tag)?;
    let published_at = opt_str(obj, "published_at");
    let release_url = opt_str(obj, "html_url");

    let mut assets = Vec::new();
    if let Some(arr) = find_key(obj, "assets").and_then(JsonValue::as_array) {
        for item in arr {
            if let Some(aobj) = item.as_object()
                && let (Ok(name), Ok(url)) =
                    (req_str(aobj, "name"), req_str(aobj, "browser_download_url"))
            {
                assets.push(UpdateAsset {
                    name,
                    target: None,
                    sha256: String::new(),
                    url,
                });
            }
        }
    }

    Ok(UpdateManifest {
        schema: "github.release/v3".to_owned(),
        package: env!("CARGO_PKG_NAME").to_owned(),
        version,
        tag,
        published_at,
        release_url,
        changelog_url: None,
        min_rust_version: None,
        assets,
    })
}

/// Parse a Cargo sparse-index JSONL document (such as a private `tempext`
/// Cargo registry) and select the highest non-yanked semantic version.
///
/// # Errors
///
/// Returns an error if the index has malformed JSON lines or zero active
/// (non-yanked) versions.
pub fn parse_cargo_sparse_index_jsonl(
    raw: &str,
    package: &str,
) -> Result<UpdateManifest, UpdateCheckError> {
    let mut best: Option<(SemVer, String)> = None;
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let val = JsonParser::new(trimmed).parse_root().map_err(|err| {
            UpdateCheckError::InvalidPayload(format!("sparse index line {}: {err}", idx + 1))
        })?;
        let obj = val.as_object().ok_or_else(|| {
            UpdateCheckError::InvalidPayload(format!(
                "sparse index line {} is not an object",
                idx + 1
            ))
        })?;
        if find_key(obj, "yanked").and_then(JsonValue::as_bool) == Some(true) {
            continue;
        }
        let vers_str = req_str(obj, "vers")?;
        let vers = SemVer::parse(&vers_str)?;
        let cksum = opt_str(obj, "cksum").unwrap_or_default();
        if best.as_ref().is_none_or(|(cur, _)| vers > *cur) {
            best = Some((vers, cksum));
        }
    }

    let (version, cksum) = best.ok_or_else(|| {
        UpdateCheckError::InvalidPayload(format!(
            "no active (non-yanked) versions found for '{package}'"
        ))
    })?;

    let tag = format!("v{version}");
    let assets = if cksum.is_empty() {
        Vec::new()
    } else {
        vec![UpdateAsset {
            name: format!("{package}-{version}.crate"),
            target: Some("crate".to_owned()),
            sha256: cksum,
            url: String::new(),
        }]
    };

    Ok(UpdateManifest {
        schema: "cargo.sparse-index/v1".to_owned(),
        package: package.to_owned(),
        version,
        tag,
        published_at: None,
        release_url: None,
        changelog_url: None,
        min_rust_version: None,
        assets,
    })
}

// ============================================================================
// Minimal zero-dependency RFC 8259 JSON parser (bounded depth)
// ============================================================================

const MAX_JSON_DEPTH: usize = 32;

#[derive(Debug)]
enum JsonValue {
    Null,
    Bool(bool),
    Number,
    Str(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

impl JsonValue {
    fn as_object(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(arr) => Some(arr),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

fn find_key<'a>(obj: &'a [(String, JsonValue)], key: &str) -> Option<&'a JsonValue> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn req_str(obj: &[(String, JsonValue)], key: &str) -> Result<String, UpdateCheckError> {
    find_key(obj, key)
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            UpdateCheckError::InvalidPayload(format!("missing or empty string field '{key}'"))
        })
}

fn opt_str(obj: &[(String, JsonValue)], key: &str) -> Option<String> {
    find_key(obj, key)
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    const fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn parse_root(mut self) -> Result<JsonValue, UpdateCheckError> {
        let value = self.parse_value(0)?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(UpdateCheckError::InvalidPayload(
                "trailing bytes after JSON value".into(),
            ));
        }
        Ok(value)
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\n' | b'\r' | b'\t') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, UpdateCheckError> {
        if depth > MAX_JSON_DEPTH {
            return Err(UpdateCheckError::InvalidPayload(
                "JSON nesting depth limit exceeded".into(),
            ));
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(JsonValue::Str),
            Some(b't') => self.expect_lit(b"true").map(|()| JsonValue::Bool(true)),
            Some(b'f') => self.expect_lit(b"false").map(|()| JsonValue::Bool(false)),
            Some(b'n') => self.expect_lit(b"null").map(|()| JsonValue::Null),
            Some(b'-' | b'0'..=b'9') => self.skip_number().map(|()| JsonValue::Number),
            _ => Err(UpdateCheckError::InvalidPayload(format!(
                "unexpected JSON token at byte {}",
                self.pos
            ))),
        }
    }

    fn expect_lit(&mut self, lit: &[u8]) -> Result<(), UpdateCheckError> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(UpdateCheckError::InvalidPayload(format!(
                "invalid JSON literal at byte {}",
                self.pos
            )))
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, UpdateCheckError> {
        self.pos += 1; // '{'
        self.skip_ws();
        let mut entries = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(UpdateCheckError::InvalidPayload(format!(
                    "expected object key at byte {}",
                    self.pos
                )));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(UpdateCheckError::InvalidPayload(format!(
                    "expected ':' after key at byte {}",
                    self.pos
                )));
            }
            self.pos += 1;
            let val = self.parse_value(depth)?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(entries));
                }
                _ => {
                    return Err(UpdateCheckError::InvalidPayload(format!(
                        "expected ',' or '}}' at byte {}",
                        self.pos
                    )));
                }
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, UpdateCheckError> {
        self.pos += 1; // '['
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let val = self.parse_value(depth)?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => {
                    return Err(UpdateCheckError::InvalidPayload(format!(
                        "expected ',' or ']' at byte {}",
                        self.pos
                    )));
                }
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, UpdateCheckError> {
        self.pos += 1; // opening '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos).ok_or_else(|| {
                        UpdateCheckError::InvalidPayload("unterminated escape".into())
                    })?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = self.bytes.get(self.pos..self.pos + 4).ok_or_else(|| {
                                UpdateCheckError::InvalidPayload("truncated \\u escape".into())
                            })?;
                            self.pos += 4;
                            let hex_str = std::str::from_utf8(hex).map_err(|_| {
                                UpdateCheckError::InvalidPayload("invalid \\u escape".into())
                            })?;
                            let code = u32::from_str_radix(hex_str, 16).map_err(|_| {
                                UpdateCheckError::InvalidPayload("invalid hex in \\u escape".into())
                            })?;
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            } else {
                                out.push('\u{FFFD}');
                            }
                        }
                        _ => {
                            return Err(UpdateCheckError::InvalidPayload(format!(
                                "invalid escape sequence at byte {}",
                                self.pos
                            )));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(UpdateCheckError::InvalidPayload(
                        "unescaped control character in JSON string".into(),
                    ));
                }
                _ => {
                    let start = self.pos - 1;
                    let rest = std::str::from_utf8(&self.bytes[start..]).map_err(|_| {
                        UpdateCheckError::InvalidPayload("invalid UTF-8 in JSON string".into())
                    })?;
                    if let Some(ch) = rest.chars().next() {
                        out.push(ch);
                        self.pos = start + ch.len_utf8();
                    }
                }
            }
        }
        Err(UpdateCheckError::InvalidPayload(
            "unterminated JSON string".into(),
        ))
    }

    fn skip_number(&mut self) -> Result<(), UpdateCheckError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut digits = 0usize;
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
            digits += 1;
        }
        if digits == 0 {
            return Err(UpdateCheckError::InvalidPayload(format!(
                "invalid number at byte {start}"
            )));
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let mut frac = 0usize;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
                frac += 1;
            }
            if frac == 0 {
                return Err(UpdateCheckError::InvalidPayload(format!(
                    "invalid fractional number at byte {start}"
                )));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut exp = 0usize;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
                exp += 1;
            }
            if exp == 0 {
                return Err(UpdateCheckError::InvalidPayload(format!(
                    "invalid exponent at byte {start}"
                )));
            }
        }
        Ok(())
    }
}

fn push_json_str(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_kv_str(out: &mut String, key: &str, val: &str, comma: bool) {
    if comma {
        out.push(',');
    }
    push_json_str(out, key);
    out.push(':');
    push_json_str(out, val);
}

fn push_kv_opt_str(out: &mut String, key: &str, val: Option<&str>) {
    out.push(',');
    push_json_str(out, key);
    out.push(':');
    match val {
        Some(v) => push_json_str(out, v),
        None => out.push_str("null"),
    }
}
