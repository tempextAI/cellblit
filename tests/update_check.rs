//! End-to-end behavioral tests and negative controls for the check-for-updates
//! module (`cellblit::update_check`) and demo CLI `--check-updates`
//! flags.

use std::fs;
use std::process::Command;

use cellblit::update_check::{
    SemVer, UpdateChannel, UpdateCheckConfig, UpdateCheckError, UpdateSource, UpdateStatus,
    check_for_updates, parse_cargo_sparse_index_jsonl, parse_github_release_json,
    parse_update_manifest_json,
};

#[test]
fn semver_parsing_ordering_and_negative_controls() {
    let v0_9_0 = SemVer::parse("0.9.0").expect("parse 0.9.0");
    let v0_39_1 = SemVer::parse("v0.39.1").expect("parse v0.39.1");
    let v0_39_2_rc1 = SemVer::parse("0.39.2-rc.1").expect("parse 0.39.2-rc.1");
    let v0_39_2_rc10 = SemVer::parse("0.39.2-rc.10").expect("parse 0.39.2-rc.10");
    let v0_39_2 = SemVer::parse("v0.39.2").expect("parse v0.39.2");

    assert!(v0_9_0 < v0_39_1);
    assert!(v0_39_1 < v0_39_2_rc1);
    assert!(v0_39_2_rc1 < v0_39_2_rc10);
    assert!(v0_39_2_rc10 < v0_39_2);
    assert_eq!(v0_39_2.to_string(), "0.39.2");
    assert_eq!(v0_39_2_rc1.to_string(), "0.39.2-rc.1");

    // Negative controls: malformed versions must fail closed.
    for bad in ["", "v", "1.2", "1.2.3.4", "1.a.3", "-1.0.0", "0.39.2-"] {
        assert!(
            SemVer::parse(bad).is_err(),
            "expected SemVer::parse({bad:?}) to fail"
        );
    }
}

#[test]
fn update_manifest_parser_accepts_valid_and_rejects_malformed() {
    let valid = r#"{
  "schema": "tempext.update-manifest/1",
  "package": "cellblit",
  "version": "0.39.2",
  "tag": "v0.39.2",
  "published_at": "2026-12-25T16:00:00Z",
  "release_url": "https://github.com/tempextAI/cellblit/releases/tag/v0.39.2",
  "changelog_url": "https://github.com/tempextAI/cellblit/blob/main/CHANGELOG.md",
  "min_rust_version": "1.100",
  "assets": [
    {
      "name": "cellblit-demos-0.39.2-aarch64-apple-darwin.tar.gz",
      "target": "aarch64-apple-darwin",
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "url": "https://github.com/tempextAI/cellblit/releases/download/v0.39.2/cellblit-demos-0.39.2-aarch64-apple-darwin.tar.gz"
    }
  ]
}"#;

    let manifest = parse_update_manifest_json(valid).expect("parse valid manifest");
    assert_eq!(manifest.package, "cellblit");
    assert_eq!(manifest.version, SemVer::parse("0.39.2").expect("semver"));
    assert_eq!(manifest.tag, "v0.39.2");
    assert_eq!(manifest.assets.len(), 1);
    assert_eq!(
        manifest.assets[0].target.as_deref(),
        Some("aarch64-apple-darwin")
    );

    // Negative controls.
    let wrong_schema = valid.replace("tempext.update-manifest/1", "unknown/99");
    assert!(matches!(
        parse_update_manifest_json(&wrong_schema),
        Err(UpdateCheckError::InvalidPayload(_))
    ));
    let bad_version = valid.replace("\"0.39.2\"", "\"not-a-semver\"");
    assert!(parse_update_manifest_json(&bad_version).is_err());
    assert!(parse_update_manifest_json("{broken json").is_err());
}

#[test]
fn github_release_and_cargo_sparse_parsers_handle_real_and_hostile_inputs() {
    let gh_json = r#"{
  "tag_name": "v0.40.0",
  "draft": false,
  "prerelease": false,
  "published_at": "2026-12-26T00:00:00Z",
  "html_url": "https://github.com/tempextAI/cellblit/releases/tag/v0.40.0"
}"#;
    let gh = parse_github_release_json(gh_json).expect("parse github release");
    assert_eq!(gh.version, SemVer::parse("0.40.0").expect("semver"));
    assert_eq!(gh.tag, "v0.40.0");

    // Draft release must be rejected.
    let gh_draft = gh_json.replace("\"draft\": false", "\"draft\": true");
    assert!(parse_github_release_json(&gh_draft).is_err());

    // Unsorted Cargo sparse index with yanked newest version must pick highest non-yanked semver.
    let sparse_jsonl = concat!(
        r#"{"name":"cellblit","vers":"0.9.0","cksum":"aaaa","yanked":false}"#,
        "\n",
        r#"{"name":"cellblit","vers":"0.39.2","cksum":"bbbb","yanked":false}"#,
        "\n",
        r#"{"name":"cellblit","vers":"0.40.0","cksum":"cccc","yanked":true}"#,
        "\n",
        r#"{"name":"cellblit","vers":"0.39.1","cksum":"dddd","yanked":false}"#,
        "\n",
    );
    let sparse =
        parse_cargo_sparse_index_jsonl(sparse_jsonl, "cellblit").expect("parse sparse");
    assert_eq!(sparse.version, SemVer::parse("0.39.2").expect("semver"));

    // All-yanked sparse index must fail closed.
    let all_yanked = r#"{"name":"cellblit","vers":"0.39.2","cksum":"bbbb","yanked":true}"#;
    assert!(parse_cargo_sparse_index_jsonl(all_yanked, "cellblit").is_err());
}

#[test]
fn check_for_updates_status_transitions_and_security_controls() {
    let payload = r#"{
  "schema": "tempext.update-manifest/1",
  "package": "cellblit",
  "version": "0.39.2",
  "tag": "v0.39.2",
  "published_at": "2026-12-25T16:00:00Z",
  "release_url": "https://github.com/tempextAI/cellblit/releases/tag/v0.39.2",
  "changelog_url": "https://github.com/tempextAI/cellblit/blob/main/CHANGELOG.md",
  "assets": []
}"#;

    let report_behind = check_for_updates(&UpdateCheckConfig {
        current_version: SemVer::parse("0.39.1").expect("semver"),
        channel: UpdateChannel::UpdateManifest,
        source: UpdateSource::Payload(payload.to_owned()),
        ..UpdateCheckConfig::default()
    })
    .expect("check behind");
    assert_eq!(report_behind.status, UpdateStatus::UpdateAvailable);
    assert!(
        report_behind
            .to_json()
            .contains("\"status\":\"update_available\"")
    );
    assert!(
        report_behind
            .to_human_summary()
            .contains("Update available")
    );

    let report_equal = check_for_updates(&UpdateCheckConfig {
        current_version: SemVer::parse("0.39.2").expect("semver"),
        channel: UpdateChannel::UpdateManifest,
        source: UpdateSource::Payload(payload.to_owned()),
        ..UpdateCheckConfig::default()
    })
    .expect("check equal");
    assert_eq!(report_equal.status, UpdateStatus::UpToDate);
    assert!(report_equal.to_json().contains("\"status\":\"up_to_date\""));

    let report_ahead = check_for_updates(&UpdateCheckConfig {
        current_version: SemVer::parse("0.40.0").expect("semver"),
        channel: UpdateChannel::UpdateManifest,
        source: UpdateSource::Payload(payload.to_owned()),
        ..UpdateCheckConfig::default()
    })
    .expect("check ahead");
    assert_eq!(report_ahead.status, UpdateStatus::AheadOfRelease);

    // Negative control: plain HTTP URL must be refused by default.
    let insecure = check_for_updates(&UpdateCheckConfig {
        current_version: SemVer::parse("0.39.1").expect("semver"),
        channel: UpdateChannel::UpdateManifest,
        source: UpdateSource::Url("http://example.invalid/update-manifest.json".to_owned()),
        ..UpdateCheckConfig::default()
    });
    assert!(matches!(insecure, Err(UpdateCheckError::InsecureUrl(_))));
}

#[test]
fn cli_check_updates_runs_end_to_end_against_local_manifest_and_fails_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let manifest_path = dir.path().join("update-manifest.json");
    let manifest = r#"{
  "schema": "tempext.update-manifest/1",
  "package": "cellblit",
  "version": "99.0.0",
  "tag": "v99.0.0",
  "published_at": "2026-12-25T16:00:00Z",
  "release_url": "https://github.com/tempextAI/cellblit/releases/tag/v99.0.0",
  "changelog_url": "https://github.com/tempextAI/cellblit/blob/main/CHANGELOG.md",
  "assets": []
}"#;
    fs::write(&manifest_path, manifest).expect("write manifest");

    for bin in [
        env!("CARGO_BIN_EXE_demo_showcase"),
        env!("CARGO_BIN_EXE_demo_wow"),
    ] {
        let out = Command::new(bin)
            .args([
                "--check-updates-json",
                "--update-manifest",
                manifest_path.to_str().expect("utf8 path"),
            ])
            .output()
            .expect("run bin --check-updates-json");
        assert!(
            out.status.success(),
            "expected {bin} --check-updates-json to succeed; stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("\"status\":\"update_available\""),
            "expected update_available in {stdout}"
        );
        assert!(
            stdout.contains("\"latest\":\"99.0.0\""),
            "expected latest 99.0.0 in {stdout}"
        );
    }

    // Negative control: corrupt manifest must exit non-zero.
    let corrupt_path = dir.path().join("corrupt.json");
    fs::write(&corrupt_path, "{not valid json").expect("write corrupt");
    let bad = Command::new(env!("CARGO_BIN_EXE_demo_showcase"))
        .args([
            "--check-updates",
            "--update-manifest",
            corrupt_path.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run corrupt check");
    assert!(
        !bad.status.success(),
        "corrupt manifest must fail closed with non-zero exit"
    );
}
