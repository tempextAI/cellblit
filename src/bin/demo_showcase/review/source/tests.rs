#![cfg(test)]

mod contracts;
mod negative;
mod repository;
mod unit;
mod working_tree;

use super::*;
use contracts::hunk;
use negative::unix_symlink_contract;
use repository::{
    head_movement_seam_contract, repository_authority_contract, root_replacement_contract,
    sha256_repository_contract,
};
use working_tree::{
    limits_and_typed_failures_contract, process_lifecycle_contract, reload_atomicity_contract,
    untracked_bounds_and_confinement_contract, working_tree_completeness_contract,
};

/// RAII guard that removes every temporary path it owns, including external
/// symlinks created inside the base directory.
struct TempRepo {
    base: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        match fs::remove_dir_all(&self.base) {
            Ok(()) | Err(_) => (),
        }
    }
}

impl TempRepo {
    fn new(tag: &str) -> Result<Self, ReviewSourceError> {
        let base = std::env::temp_dir().join(format!("prs-v1-{}-{tag}", std::process::id()));
        match fs::remove_dir_all(&base) {
            Ok(()) | Err(_) => (),
        }
        fs::create_dir_all(&base)?;
        Ok(Self {
            base: base.canonicalize()?,
        })
    }

    fn repo(&self) -> PathBuf {
        self.base.join("repo")
    }
}

struct Fixture {
    repo: TempRepo,
    workspace: WorkspaceId,
    adapter: ShowcaseGitSourceAdapter,
    current: ReviewArtifactV1,
    base: String,
}

fn limits() -> ReviewSourceLimitsV1 {
    ReviewSourceLimitsV1 {
        max_files: 32,
        max_bytes: 1 << 20,
        max_lines: 4096,
        max_hunks: 128,
        max_process_output: 1 << 20,
        deadline: Duration::from_secs(10),
    }
}
fn request(
    workspace: &WorkspaceId,
    limits: ReviewSourceLimitsV1,
    expected: u64,
    invocation: u64,
) -> ReviewSourceRequestV1 {
    ReviewSourceRequestV1 {
        workspace_id: workspace.clone(),
        comparison: ReviewComparisonV1 {
            base: ReviewRevisionV1::GitObject("HEAD".to_owned()),
            target: ReviewRevisionV1::WorkingTree,
        },
        limits,
        invocation_id: InvocationId(invocation),
        cancellation: CancellationToken::default(),
        expected_source_revision: expected,
    }
}
fn test_git_program() -> Result<PathBuf, ReviewSourceError> {
    resolve_git_program(None, TRUSTED_GIT_CANDIDATES)
}
fn fixed_test_git_program() -> Result<PathBuf, ReviewSourceError> {
    for candidate in TRUSTED_GIT_CANDIDATES {
        if let Ok(program) = validate_git_program(Path::new(candidate)) {
            return Ok(program);
        }
    }
    Err(ReviewSourceError::InvalidMetadata("git executable"))
}
fn production_source_text() -> Result<&'static str, ReviewSourceError> {
    const PRODUCTION: &str = concat!(
        include_str!("types.rs"),
        "\n",
        include_str!("confinement.rs"),
        "\n",
        include_str!("adapter.rs"),
        "\n",
        include_str!("artifact.rs"),
        "\n",
        include_str!("parser.rs"),
        "\n",
        include_str!("working_tree.rs"),
        "\n",
        include_str!("process.rs"),
        "\n",
        include_str!("digest.rs"),
    );
    if PRODUCTION.is_empty() {
        Err(ReviewSourceError::InvalidMetadata(
            "production source boundary",
        ))
    } else {
        Ok(PRODUCTION)
    }
}
fn function_text<'a>(source: &'a str, signature: &str) -> Result<&'a str, ReviewSourceError> {
    let start = source
        .find(signature)
        .ok_or(ReviewSourceError::InvalidMetadata("function boundary"))?;
    let function = &source[start..];
    let open = function
        .find('{')
        .ok_or(ReviewSourceError::InvalidMetadata("function boundary"))?;
    let mut depth = 0_usize;
    for (offset, byte) in function.as_bytes()[open..].iter().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth
                    .checked_sub(1)
                    .ok_or(ReviewSourceError::InvalidMetadata("function boundary"))?;
                if depth == 0 {
                    return Ok(&function[..=open + offset]);
                }
            }
            _ => {}
        }
    }
    Err(ReviewSourceError::InvalidMetadata("function boundary"))
}
fn source_without_function(source: &str, function: &str) -> Result<String, ReviewSourceError> {
    let start = source
        .find(function)
        .ok_or(ReviewSourceError::InvalidMetadata("function boundary"))?;
    if function.is_empty() {
        return Err(ReviewSourceError::InvalidMetadata("function boundary"));
    }
    let mut scanned = String::with_capacity(source.len() - function.len());
    scanned.push_str(&source[..start]);
    scanned.push_str(&source[start + function.len()..]);
    Ok(scanned)
}
fn git(root: &Path, args: &[&str]) -> Result<(), ReviewSourceError> {
    git_with_program(root, args, &test_git_program()?)
}
fn git_with_program(root: &Path, args: &[&str], program: &Path) -> Result<(), ReviewSourceError> {
    let output = Command::new(program)
        .current_dir(root)
        .args(args)
        .output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(ReviewSourceError::Process(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ))
    }
}
fn rev_parse_head(root: &Path) -> Result<String, ReviewSourceError> {
    let output = Command::new(test_git_program()?)
        .current_dir(root)
        .args(["rev-parse", "HEAD"])
        .output()?;
    if !output.status.success() {
        return Err(ReviewSourceError::Process(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
fn write(root: &Path, name: &str, bytes: &[u8]) -> Result<(), ReviewSourceError> {
    if let Some(parent) = Path::new(name).parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(root.join(parent))?;
    }
    fs::write(root.join(name), bytes)?;
    Ok(())
}
fn shell_single_quote(value: &str) -> String {
    value.replace('\'', "'\"'\"'")
}
fn hex(digest: [u8; 32]) -> String {
    hex_encode(&digest)
}
#[cfg(test)]
fn spawn_shell(script: &str) -> Result<Child, ReviewSourceError> {
    let mut command = Command::new("sh");
    command
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    isolate_child_process(&mut command);
    Ok(command.spawn()?)
}
fn init_repo(root: &Path, extra_init: &[&str]) -> Result<(), ReviewSourceError> {
    init_repo_with_program(root, extra_init, &test_git_program()?)
}
fn init_repo_with_program(
    root: &Path,
    extra_init: &[&str],
    program: &Path,
) -> Result<(), ReviewSourceError> {
    fs::create_dir_all(root)?;
    let mut arguments = vec!["init"];
    arguments.extend_from_slice(extra_init);
    git_with_program(root, &arguments, program)?;
    git_with_program(
        root,
        &["config", "user.email", "test@example.invalid"],
        program,
    )?;
    git_with_program(root, &["config", "user.name", "Test"], program)?;
    Ok(())
}
fn find_file<'a>(files: &'a [TypedFilePatch], name: &str) -> Option<&'a TypedFilePatch> {
    files.iter().find(|file| {
        file.old_path
            .as_ref()
            .is_some_and(|path| path.as_str() == name)
            || file
                .new_path
                .as_ref()
                .is_some_and(|path| path.as_str() == name)
    })
}
fn rows_of(file: &TypedFilePatch) -> &[TypedRow] {
    match file.hunks.first() {
        Some(hunk) => &hunk.rows,
        None => &[],
    }
}

/// Real SHA-1 repository with an initial commit and a fully populated
/// working tree, loaded once while empty.
fn working_tree_fixture() -> Result<Fixture, ReviewSourceError> {
    let temp = TempRepo::new("main")?;
    let root = temp.repo();
    init_repo(&root, &[])?;
    for (name, bytes) in [
        ("mod.txt", b"before\n".as_slice()),
        ("gone.txt", b"gone\n".as_slice()),
        ("old.txt", b"rename\n".as_slice()),
        ("binmod.dat", &[0, 1, 2][..]),
        ("bindel.dat", &[0, 3, 4, 5][..]),
        ("space name.txt", b"one\ntwo\n".as_slice()),
        ("unic\u{f6}d\u{e9} \u{3b1}.rs", b"fn a() {}\n".as_slice()),
        ("nonl1.txt", b"a\nb".as_slice()),
        ("nonl2.txt", b"c\nl\n".as_slice()),
        ("sub/nested.txt", b"n\n".as_slice()),
    ] {
        write(&root, name, bytes)?;
    }
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-m", "initial"])?;
    let workspace = WorkspaceId::new("matrix")?;
    let git_program = test_git_program()?;
    let adapter = ShowcaseGitSourceAdapter::new(workspace.clone(), root, Some(&git_program))?;
    let empty = adapter.load(&request(&workspace, limits(), 0, 1))?;
    assert!(
        empty.artifact().files().is_empty(),
        "expected empty, got {:?}",
        empty.artifact().files()
    );
    assert_eq!(empty.artifact().source_revision(), 1);
    assert_eq!(empty.expected_source_revision(), 0);
    assert_eq!(empty.invocation_id(), InvocationId(1));
    let current = accept_reload(None, InvocationId(1), &empty, limits())?;
    let base = match &current.comparison().base {
        ReviewRevisionV1::GitObject(value) => value.clone(),
        ReviewRevisionV1::WorkingTree => {
            return Err(ReviewSourceError::InvalidMetadata("base"));
        }
    };
    Ok(Fixture {
        repo: temp,
        workspace,
        adapter,
        current,
        base,
    })
}
