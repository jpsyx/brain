//! Compiled native disposable frontend fixture for unit tests.
//!
//! Compiles a tiny std-only Mach-O/ELF binary once per test process (cached by
//! content SHA-256 in `<target>/tmp/`) so process-level probe tests execute real
//! native binaries in sub-millisecond time without interpreter shebangs.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use sha2::{Digest as _, Sha256};

static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);
static COMPILED_BIN: OnceLock<PathBuf> = OnceLock::new();

const FIXTURE_SOURCE: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/fixture_bin.rs"));

fn target_tmp_dir() -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|value| !value.is_empty())
        .map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("target"),
            PathBuf::from,
        );
    base.join("tmp")
}

fn fixture_source_tag() -> String {
    let digest = Sha256::digest(FIXTURE_SOURCE.as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn same_inode(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;

    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(ma), Ok(mb)) => ma.is_file() && mb.is_file() && ma.dev() == mb.dev() && ma.ino() == mb.ino(),
        _ => false,
    }
}

pub(crate) fn fixture_binary() -> &'static Path {
    COMPILED_BIN
        .get_or_init(|| {
            let cache_dir = target_tmp_dir();
            fs::create_dir_all(&cache_dir).expect("create target/tmp for test fixture");
            let bin_path = cache_dir.join(format!("brain-test-fixture-{}", fixture_source_tag()));
            if fs::metadata(&bin_path).is_ok_and(|m| m.is_file() && m.len() > 0) {
                return bin_path;
            }
            let pid = std::process::id();
            let src_path = cache_dir.join(format!("brain-test-fixture-{pid}.rs"));
            let tmp_bin = cache_dir.join(format!("brain-test-fixture-{pid}.bin"));
            fs::write(&src_path, FIXTURE_SOURCE).expect("write fixture source");
            let status = Command::new("rustc")
                .stdin(Stdio::null())
                .args(["--edition=2021", "-C", "opt-level=0", "-o"])
                .arg(&tmp_bin)
                .arg(&src_path)
                .status()
                .expect("run rustc for test fixture");
            let _ = fs::remove_file(&src_path);
            assert!(status.success(), "rustc failed building test fixture");
            {
                use std::os::unix::fs::PermissionsExt as _;
                let _ = fs::set_permissions(&tmp_bin, fs::Permissions::from_mode(0o555));
            }
            let _ = fs::rename(&tmp_bin, &bin_path);
            let final_path = if fs::metadata(&bin_path).is_ok_and(|m| m.is_file() && m.len() > 0) {
                bin_path
            } else {
                tmp_bin
            };
            // Warm macOS per-inode code-signature evaluation once outside probe timers.
            let _ = Command::new(&final_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            final_path
        })
        .as_path()
}

pub(crate) fn install_fixture(dir: &Path, name: &str, cfg: &str) -> PathBuf {
    let dest = dir.join(name);
    let src = fixture_binary();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    if !same_inode(&dest, src) {
        let tmp = dir.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
        let _ = fs::remove_file(&tmp);
        if fs::hard_link(src, &tmp).is_err() {
            fs::copy(src, &tmp).expect("copy compiled test fixture");
        }
        if fs::rename(&tmp, &dest).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
    let cfg_path = PathBuf::from(format!("{}.cfg", dest.display()));
    let tmp_cfg = dir.join(format!(".{name}.{}.{seq}.cfg.tmp", std::process::id()));
    fs::write(&tmp_cfg, cfg).expect("write fixture cfg");
    let _ = fs::rename(&tmp_cfg, &cfg_path);
    dest
}

pub(crate) fn install_distinct_copy(dir: &Path, name: &str, cfg: &str) -> PathBuf {
    let dest = dir.join(name);
    let src = fixture_binary();
    let _ = fs::remove_file(&dest);
    fs::copy(src, &dest).expect("copy distinct compiled test fixture");
    fs::write(format!("{}.cfg", dest.display()), cfg).expect("write fixture cfg");
    dest
}

pub(crate) fn wrap_script(dir: &Path, name: &str, script: &Path, env: &[(&str, &str)]) -> PathBuf {
    let mut cfg = format!("EXEC_TARGET={}\n", script.display());
    for (key, value) in env {
        let _ = writeln!(cfg, "ENV:{key}={value}");
    }
    install_fixture(dir, name, &cfg)
}

pub(crate) fn install_fake_codex(dir: &Path, name: &str) -> PathBuf {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join("codex/fake_codex.sh");
    wrap_script(dir, name, &script, &[])
}

pub(crate) fn repo_fake_bin(rel_script: &str, bin_name: &str) -> PathBuf {
    let cache_dir = target_tmp_dir().join("fake-bins");
    fs::create_dir_all(&cache_dir).expect("create fake-bins dir");
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel_script);
    wrap_script(&cache_dir, bin_name, &script, &[])
}

static FAKE_CLAUDE: OnceLock<PathBuf> = OnceLock::new();
static FAKE_CODEX: OnceLock<PathBuf> = OnceLock::new();
static FAKE_OPENCODE: OnceLock<PathBuf> = OnceLock::new();
static FAKE_PI: OnceLock<PathBuf> = OnceLock::new();
static CAPTURE_OPENCODE: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn fake_claude_bin() -> &'static Path {
    FAKE_CLAUDE
        .get_or_init(|| repo_fake_bin("claude/fake_claude.sh", "fake-claude"))
        .as_path()
}

pub(crate) fn fake_codex_bin() -> &'static Path {
    FAKE_CODEX
        .get_or_init(|| repo_fake_bin("codex/fake_codex.sh", "fake-codex"))
        .as_path()
}

pub(crate) fn fake_opencode_bin() -> &'static Path {
    FAKE_OPENCODE
        .get_or_init(|| repo_fake_bin("opencode/fake_opencode.sh", "fake-opencode"))
        .as_path()
}

pub(crate) fn fake_pi_bin() -> &'static Path {
    FAKE_PI
        .get_or_init(|| repo_fake_bin("pi/fake_pi.sh", "fake-pi"))
        .as_path()
}

pub(crate) fn capture_opencode_bin() -> &'static Path {
    CAPTURE_OPENCODE
        .get_or_init(|| repo_fake_bin("opencode/capture_opencode.sh", "capture-opencode"))
        .as_path()
}

/// A preflight for a `kind` agent that never answers what `config` leaves out,
/// with so little time left that every check runs out of it.
pub(crate) fn unanswering_preflight(
    kind: crate::agent::AgentKind,
    config: &str,
) -> (tempfile::TempDir, crate::agent::preflight::Preflight) {
    let directory = tempfile::tempdir().expect("temporary agent command");
    let binary = install_fixture(
        directory.path(),
        "never-answers",
        &format!("{config}SLEEP_MS=30000\n"),
    );
    let preflight = crate::agent::preflight::Preflight::for_command(
        kind,
        &crate::agent::frontend::shell_quote(&binary.display().to_string()),
        None,
        None,
        None,
        crate::agent::Budget::default_now(),
        crate::agent::CancelToken::new(),
    )
    .expect("an installed command passes preflight");
    (directory, preflight.with_little_time())
}
