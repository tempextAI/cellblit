use super::*;

#[cfg(unix)]
#[test]
fn source_contract_matrix() -> Result<(), ReviewSourceError> {
    identity_and_encoding_contract()?;
    canonical_negative_contract()?;
    git_program_validation_contract()?;
    quoted_patch_parsing_contract()?;
    let fixture = working_tree_fixture()?;
    repository_authority_contract(&fixture)?;
    root_replacement_contract()?;
    head_movement_seam_contract()?;
    sha256_repository_contract()?;
    working_tree_completeness_contract(&fixture)?;
    untracked_bounds_and_confinement_contract()?;
    limits_and_typed_failures_contract(&fixture)?;
    reload_atomicity_contract(&fixture)?;
    process_lifecycle_contract()?;
    unix_symlink_contract(&fixture)?;
    Ok(())
}

#[test]
fn production_git_path_source_guard() -> Result<(), ReviewSourceError> {
    let production_source = production_source_text()?;
    assert!(
        production_source.lines().count() >= 1000,
        "the production source scan must cover at least 1000 lines"
    );
    let sanitize_function = function_text(production_source, "fn sanitize_git_env(")?;
    assert!(!sanitize_function.is_empty(), "expected a non-empty value");
    let scanned = source_without_function(production_source, sanitize_function)?;
    for prohibited in [
        "\"PATH\"",
        "split_paths",
        "concat!",
        "env::var(",
        "env::var_os(",
    ] {
        assert!(
            !scanned.contains(prohibited),
            "production source outside sanitize_git_env contains {prohibited}"
        );
    }
    Ok(())
}

#[test]
fn public_constructor_is_single_delegation() -> Result<(), ReviewSourceError> {
    let production_source = production_source_text()?;
    let adapter_impl = production_source
        .find("impl ShowcaseGitSourceAdapter {")
        .map(|start| &production_source[start..])
        .ok_or(ReviewSourceError::InvalidMetadata("constructor boundary"))?;
    let constructor = function_text(adapter_impl, "    pub fn new(")?;
    assert!(!constructor.is_empty(), "expected a non-empty value");
    assert_eq!(constructor.matches("new_with_git_candidates").count(), 1);
    assert_eq!(constructor.matches("Self::").count(), 1);
    for prohibited in ["env::", "var", "PATH", "concat!", "split("] {
        assert!(
            !constructor.contains(prohibited),
            "public constructor contains prohibited token {prohibited}"
        );
    }
    Ok(())
}

/// Locks the SHA-256 known-answer vectors, the exact canonical wire bytes
/// for a small fixture, and the digest over those bytes.
pub fn identity_and_encoding_contract() -> Result<(), ReviewSourceError> {
    assert_eq!(
        hex(sha256(b"")),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(sha256(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(sha256(&vec![b'a'; 1_000_000])),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );

    // Mirror writer: the expected wire is assembled independently of the
    // production encoder, one tag and length prefix at a time.
    let mut expected = Vec::new();
    expected.extend_from_slice(DOMAIN);
    lock_field(
        &mut expected,
        1,
        b"0123456789abcdef0123456789abcdef01234567",
    );
    lock_field(&mut expected, 2, b"WorkingTree");
    lock_field(&mut expected, 3, &1_u64.to_be_bytes());
    lock_field(&mut expected, 10, &[PatchStatus::Modified.byte()]);
    lock_field(&mut expected, 12, b"a.txt");
    lock_field(&mut expected, 14, b"a.txt");
    lock_field(&mut expected, 15, &[0]);
    lock_field(&mut expected, 16, &1_u64.to_be_bytes());
    lock_field(&mut expected, 20, &1_u64.to_be_bytes());
    lock_field(&mut expected, 21, &1_u64.to_be_bytes());
    lock_field(&mut expected, 22, &1_u64.to_be_bytes());
    lock_field(&mut expected, 23, &1_u64.to_be_bytes());
    lock_field(&mut expected, 24, &1_u64.to_be_bytes());
    lock_field(
        &mut expected,
        30,
        &[TypedRow::Context(String::new()).byte()],
    );
    lock_field(&mut expected, 31, b"x");

    let comparison = ReviewComparisonV1 {
        base: ReviewRevisionV1::GitObject("0123456789abcdef0123456789abcdef01234567".to_owned()),
        target: ReviewRevisionV1::WorkingTree,
    };
    let files = vec![TypedFilePatch {
        status: PatchStatus::Modified,
        old_path: Some(RepoPath::parse("a.txt")?),
        new_path: Some(RepoPath::parse("a.txt")?),
        binary: false,
        hunks: vec![TypedHunk {
            old_start: 1,
            old_count: 1,
            new_start: 1,
            new_count: 1,
            rows: vec![TypedRow::Context("x".to_owned())],
        }],
    }];
    let wire = canonical_bytes(&comparison, &files, limits().max_bytes)?;
    assert_eq!(wire, expected);
    assert_eq!(
        hex(sha256(&expected)),
        "384ac7eefe00a1c64aed5701371563968b824bb9f1177dc7431ae9eed3b13737"
    );
    let artifact = make_artifact(comparison.clone(), files, 1, limits())?;
    assert_eq!(artifact.artifact_sha256_hex(), hex(sha256(&expected)));

    // Deterministic sorting: two genuinely different input orders produce
    // the same wire. This fails if canonical encoding stops sorting files.
    let unordered = vec![
        patch("z.txt", vec![hunk(vec![TypedRow::Context("z".to_owned())])])?,
        patch("a.txt", vec![hunk(vec![TypedRow::Context("a".to_owned())])])?,
    ];
    let reversed: Vec<TypedFilePatch> = unordered.iter().cloned().rev().collect();
    assert_ne!(unordered[0].sort_key(), reversed[0].sort_key());
    assert_eq!(
        canonical_bytes(&comparison, &unordered, limits().max_bytes)?,
        canonical_bytes(&comparison, &reversed, limits().max_bytes)?,
    );
    Ok(())
}

/// Proves field-boundary separation, row-kind separation, option-tag
/// separation, and alternate-spelling rejection at the digest layer.
pub fn canonical_negative_contract() -> Result<(), ReviewSourceError> {
    let comparison = ReviewComparisonV1 {
        base: ReviewRevisionV1::GitObject("0".repeat(40)),
        target: ReviewRevisionV1::WorkingTree,
    };
    let budget = limits().max_bytes;
    let one_ab = vec![patch(
        "p",
        vec![hunk(vec![TypedRow::Context("ab".to_owned())])],
    )?];
    let two_split = vec![patch(
        "p",
        vec![hunk(vec![
            TypedRow::Context("a".to_owned()),
            TypedRow::Context("b".to_owned()),
        ])],
    )?];
    assert_ne!(
        canonical_bytes(&comparison, &one_ab, budget)?,
        canonical_bytes(&comparison, &two_split, budget)?,
    );
    let kind_flip = vec![patch(
        "p",
        vec![hunk(vec![TypedRow::Addition("ab".to_owned())])],
    )?];
    assert_ne!(
        canonical_bytes(&comparison, &one_ab, budget)?,
        canonical_bytes(&comparison, &kind_flip, budget)?,
    );
    let one_long = vec![patch(
        "ab",
        vec![hunk(vec![TypedRow::Context("x".to_owned())])],
    )?];
    let two_files = vec![
        patch("a", vec![hunk(vec![TypedRow::Context("x".to_owned())])])?,
        patch("b", vec![])?,
    ];
    assert_ne!(
        canonical_bytes(&comparison, &one_long, budget)?,
        canonical_bytes(&comparison, &two_files, budget)?,
    );
    let old_only = TypedFilePatch {
        status: PatchStatus::Deleted,
        old_path: Some(RepoPath::parse("p")?),
        new_path: None,
        binary: false,
        hunks: vec![],
    };
    let new_only = TypedFilePatch {
        status: PatchStatus::Added,
        old_path: None,
        new_path: Some(RepoPath::parse("p")?),
        binary: false,
        hunks: vec![],
    };
    assert_ne!(
        canonical_bytes(&comparison, &[old_only], budget)?,
        canonical_bytes(&comparison, &[new_only], budget)?,
    );
    let upper = vec![patch(
        "A",
        vec![hunk(vec![TypedRow::Context("x".to_owned())])],
    )?];
    let lower = vec![patch(
        "a",
        vec![hunk(vec![TypedRow::Context("x".to_owned())])],
    )?];
    assert_ne!(
        canonical_bytes(&comparison, &upper, budget)?,
        canonical_bytes(&comparison, &lower, budget)?,
    );
    for rejected in [
        "../x", "a/../b", "a//b", "a/", "./a", "/a", "a\\b", "", ".", "..", "a/./b",
    ] {
        assert!(RepoPath::parse(rejected).is_err(), "{rejected} parsed");
    }
    assert!(RepoPath::parse("dir/file.rs").is_ok());
    Ok(())
}

pub fn lock_field(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&(value.len() as u64).to_be_bytes());
    out.extend_from_slice(value);
}

pub fn patch(name: &str, hunks: Vec<TypedHunk>) -> Result<TypedFilePatch, ReviewSourceError> {
    Ok(TypedFilePatch {
        status: PatchStatus::Modified,
        old_path: Some(RepoPath::parse(name)?),
        new_path: Some(RepoPath::parse(name)?),
        binary: false,
        hunks,
    })
}
pub fn hunk(rows: Vec<TypedRow>) -> TypedHunk {
    TypedHunk {
        old_start: 1,
        old_count: 1,
        new_start: 1,
        new_count: 1,
        rows,
    }
}

/// Parses quoted, escaped, spaced, binary, and no-newline patch shapes
/// directly, and proves that no `diff --git` entry is ever dropped
/// silently: an unresolvable header is a typed error.
pub fn quoted_patch_parsing_contract() -> Result<(), ReviewSourceError> {
    let temp = TempRepo::new("parse")?;
    let root = temp.repo();
    fs::create_dir_all(&root)?;
    let patch = br#"diff --git "a/space n\303\244me.rs" "b/space n\303\244me.rs"
index 1111111..2222222 100644
--- "a/space n\303\244me.rs"
+++ "b/space n\303\244me.rs"
@@ -1,3 +1,3 @@
 context
-deleted
+added
\ No newline at end of file
diff --git "a/r\303\251n.yaml" "b/r\303\251n2.yaml"
similarity index 98%
rename from "r\303\251n.yaml"
rename to "r\303\251n2.yaml"
diff --git a/bin.dat b/bin.dat
index 3333333..4444444 100644
Binary files a/bin.dat and b/bin.dat differ
diff --git "a/d\303\251l.bin" "b/d\303\251l.bin"
deleted file mode 100644
Binary files "a/d\303\251l.bin" and /dev/null differ
diff --git a/plain name.txt b/plain name.txt
index 5555555..6666666 100644
--- a/plain name.txt
+++ b/plain name.txt
@@ -1,1 +1,1 @@
-old
\ No newline at end of file
+new
"#;
    let files = parse_patch(patch, &root, limits())?;
    assert_eq!(files.len(), 5, "every diff --git entry must survive");
    let quoted = &files[0];
    assert_eq!(quoted.status, PatchStatus::Modified);
    assert_eq!(
        quoted.old_path.as_ref().map(RepoPath::as_str),
        Some("space n\u{e4}me.rs")
    );
    assert_eq!(
        quoted.new_path.as_ref().map(RepoPath::as_str),
        Some("space n\u{e4}me.rs")
    );
    assert_eq!(
        rows_of(quoted),
        &[
            TypedRow::Context("context".to_owned()),
            TypedRow::Deletion("deleted".to_owned()),
            TypedRow::Addition("added".to_owned()),
            TypedRow::NewNoNewline,
        ]
    );
    let rename = &files[1];
    assert_eq!(rename.status, PatchStatus::Renamed);
    assert_eq!(
        rename.old_path.as_ref().map(RepoPath::as_str),
        Some("r\u{e9}n.yaml")
    );
    assert_eq!(
        rename.new_path.as_ref().map(RepoPath::as_str),
        Some("r\u{e9}n2.yaml")
    );
    assert!(
        rename.hunks.is_empty(),
        "expected empty, got {:?}",
        rename.hunks
    );
    let binary = &files[2];
    assert_eq!(binary.status, PatchStatus::Binary);
    assert!(binary.binary);
    assert!(
        binary.hunks.is_empty(),
        "expected empty, got {:?}",
        binary.hunks
    );
    let deleted_binary = &files[3];
    assert_eq!(deleted_binary.status, PatchStatus::Deleted);
    assert!(deleted_binary.binary);
    assert_eq!(
        deleted_binary.old_path.as_ref().map(RepoPath::as_str),
        Some("d\u{e9}l.bin")
    );
    let plain = &files[4];
    assert_eq!(plain.status, PatchStatus::Modified);
    assert_eq!(
        plain.old_path.as_ref().map(RepoPath::as_str),
        Some("plain name.txt")
    );
    assert_eq!(
        rows_of(plain),
        &[
            TypedRow::Deletion("old".to_owned()),
            TypedRow::OldNoNewline,
            TypedRow::Addition("new".to_owned()),
        ]
    );
    quoted_patch_edge_contract(&root)?;
    Ok(())
}

pub fn quoted_patch_edge_contract(root: &Path) -> Result<(), ReviewSourceError> {
    let cr_patch = b"diff --git a/crlf.txt b/crlf.txt\nindex 7777777..8888888 100644\n--- a/crlf.txt\n+++ b/crlf.txt\n@@ -1,1 +1,1 @@\n-old\r\n+new\r\n";
    let cr_files = parse_patch(cr_patch, root, limits())?;
    assert_eq!(
        rows_of(&cr_files[0]),
        &[
            TypedRow::Deletion("old\r".to_owned()),
            TypedRow::Addition("new\r".to_owned()),
        ],
        "repository-controlled CR bytes must survive source parsing"
    );
    assert_eq!(
        parse_patch(b"", root, limits())?,
        Vec::<TypedFilePatch>::new()
    );
    assert!(matches!(
        parse_patch(b"unrelated text\n", root, limits()),
        Err(ReviewSourceError::Parse(_))
    ));
    assert!(matches!(
        parse_patch(b"diff --git a/a b/c b/a b/c\n", root, limits()),
        Err(ReviewSourceError::Parse(_))
    ));
    assert!(matches!(
        dequote_git_path(r#""\777""#),
        Err(ReviewSourceError::Parse(_))
    ));
    Ok(())
}

pub fn git_program_validation_contract() -> Result<(), ReviewSourceError> {
    assert!(matches!(
        validate_git_program(Path::new("git")),
        Err(ReviewSourceError::InvalidMetadata("git executable path"))
    ));
    assert!(matches!(
        validate_git_program(Path::new("/definitely/missing/prs-v1-git")),
        Err(ReviewSourceError::Io(_))
    ));

    let temp = TempRepo::new("git-program")?;
    assert!(matches!(
        validate_git_program(&temp.base),
        Err(ReviewSourceError::InvalidMetadata("git executable"))
    ));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let non_executable = temp.base.join("git-no-execute");
        fs::write(&non_executable, b"#!/bin/sh\nexit 0\n")?;
        fs::set_permissions(&non_executable, fs::Permissions::from_mode(0o644))?;
        assert!(matches!(
            validate_git_program(&non_executable),
            Err(ReviewSourceError::InvalidMetadata("git executable"))
        ));

        let world_writable = temp.base.join("git-world-writable");
        fs::write(&world_writable, b"#!/bin/sh\nexit 0\n")?;
        fs::set_permissions(&world_writable, fs::Permissions::from_mode(0o777))?;
        assert!(matches!(
            validate_git_program(&world_writable),
            Err(ReviewSourceError::InvalidMetadata("git executable"))
        ));
    }

    let real_git = test_git_program()?;
    assert_eq!(validate_git_program(&real_git)?, real_git.canonicalize()?);
    Ok(())
}

pub struct Fixture {
    repo: TempRepo,
    workspace: WorkspaceId,
    adapter: ShowcaseGitSourceAdapter,
    current: ReviewArtifactV1,
    base: String,
}
