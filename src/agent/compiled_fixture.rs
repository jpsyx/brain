//! Compiled native disposable frontend fixture for unit tests.
//!
//! Compiles a tiny std-only Mach-O/ELF binary once per test process (cached by
//! content version in `target/tmp/`) so process-level probe tests execute real
//! native binaries in sub-millisecond time without interpreter shebangs.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

const FIXTURE_SOURCE: &str = r#"
use std::{
    env, fs,
    io::Write as _,
    os::unix::process::CommandExt as _,
    path::PathBuf,
    process::{Command, exit},
    thread,
    time::Duration,
};

fn read_file(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn main() {
    let exe = env::args_os()
        .next()
        .map(PathBuf::from)
        .filter(|p| PathBuf::from(format!("{}.cfg", p.display())).is_file())
        .unwrap_or_else(|| env::current_exe().expect("current_exe"));
    let cfg_path = PathBuf::from(format!("{}.cfg", exe.display()));
    let cfg = fs::read_to_string(&cfg_path).unwrap_or_default();
    let args: Vec<String> = env::args().skip(1).collect();

    let mut version_file = None::<String>;
    let mut version_exact_only = false;
    let mut help_file = None::<String>;
    let mut models_file = None::<String>;
    let mut models_exit = 0_i32;
    let mut default_exit = 64_i32;
    let mut exec_target = None::<String>;
    let mut extra_env = Vec::<(String, String)>::new();
    let mut require_env = Vec::<(String, String)>::new();
    let mut touch_on_any = None::<String>;
    let mut touch_flags = Vec::<(String, String)>::new();
    let mut touch_cwd = None::<(String, String)>;
    let mut pid_dir = None::<String>;
    let mut sleep_ms = 0_u64;

    for line in cfg.lines() {
        if let Some((key, val)) = line.split_once('=') {
            match key {
                "VERSION_FILE" => version_file = Some(val.to_owned()),
                "VERSION_EXACT_ONLY" => version_exact_only = val == "1",
                "HELP_FILE" => help_file = Some(val.to_owned()),
                "MODELS_FILE" => models_file = Some(val.to_owned()),
                "MODELS_EXIT" => models_exit = val.parse().unwrap_or(0),
                "DEFAULT_EXIT" => default_exit = val.parse().unwrap_or(64),
                "EXEC_TARGET" => exec_target = Some(val.to_owned()),
                "TOUCH_ON_ANY" => touch_on_any = Some(val.to_owned()),
                "PID_DIR" => pid_dir = Some(val.to_owned()),
                "SLEEP_MS" => sleep_ms = val.parse().unwrap_or(0),
                "TOUCH_FLAG" => {
                    if let Some((flag, path)) = val.split_once('|') {
                        touch_flags.push((flag.to_owned(), path.to_owned()));
                    }
                }
                "TOUCH_CWD" => {
                    if let Some((root, path)) = val.split_once('|') {
                        touch_cwd = Some((root.to_owned(), path.to_owned()));
                    }
                }
                _ if key.starts_with("ENV:") => {
                    extra_env.push((key[4..].to_owned(), val.to_owned()));
                }
                _ if key.starts_with("REQUIRE_ENV:") => {
                    require_env.push((key[12..].to_owned(), val.to_owned()));
                }
                _ => {}
            }
        }
    }

    if let Some(path) = &touch_on_any {
        let _ = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| writeln!(f, "ran"));
    }
    for (flag, path) in &touch_flags {
        if args.iter().any(|a| a == flag) {
            let _ = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut f| writeln!(f, "{flag}"));
        }
    }
    if let Some((root, path)) = &touch_cwd {
        if let (Ok(cur), Ok(expected)) = (env::current_dir().and_then(fs::canonicalize), fs::canonicalize(root)) {
            if cur == expected {
                let _ = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .and_then(|mut f| writeln!(f, "cwd={}", cur.display()));
            }
        }
    }
    for (k, expected) in &require_env {
        if env::var(k).ok().as_deref() != Some(expected.as_str()) {
            exit(64);
        }
    }
    if let Some(target) = exec_target {
        let mut cmd = Command::new(&target);
        cmd.args(&args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let err = cmd.exec();
        eprintln!("exec failed: {err}");
        exit(127);
    }
    let has_version = if version_exact_only {
        args.as_slice() == ["--version"]
    } else {
        args.iter().any(|a| a == "--version")
    };
    if has_version {
        if let Some(path) = version_file {
            print!("{}", read_file(&path));
            exit(0);
        }
    }
    if args.iter().any(|a| a == "--help") {
        if let Some(path) = help_file {
            print!("{}", read_file(&path));
            exit(0);
        }
    }
    if args.iter().any(|a| a == "--list-models") {
        if let Some(path) = models_file {
            print!("{}", read_file(&path));
            exit(models_exit);
        }
    }
    if let Some(dir) = pid_dir {
        let _ = fs::write(PathBuf::from(dir).join(std::process::id().to_string()), args.join(" "));
    }
    if sleep_ms > 0 {
        thread::sleep(Duration::from_millis(sleep_ms));
    }
    exit(default_exit);
}
"#;

static COMPILED_BIN: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn fixture_binary() -> &'static Path {
    COMPILED_BIN
        .get_or_init(|| {
            let cache_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tmp");
            fs::create_dir_all(&cache_dir).expect("create target/tmp for test fixture");
            let bin_path = cache_dir.join("brain-test-fixture-v3");
            if fs::metadata(&bin_path).is_ok_and(|m| m.is_file() && m.len() > 0) {
                return bin_path;
            }
            let pid = std::process::id();
            let src_path = cache_dir.join(format!("brain-test-fixture-{pid}.rs"));
            let tmp_bin = cache_dir.join(format!("brain-test-fixture-{pid}.bin"));
            fs::write(&src_path, FIXTURE_SOURCE).expect("write fixture source");
            let status = Command::new("rustc")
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
            if bin_path.is_file() {
                bin_path
            } else {
                tmp_bin
            }
        })
        .as_path()
}

pub(crate) fn install_fixture(dir: &Path, name: &str, cfg: &str) -> PathBuf {
    let dest = dir.join(name);
    let src = fixture_binary();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    if !dest.is_file() {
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
    use std::fmt::Write as _;

    let mut cfg = format!("EXEC_TARGET={}\n", script.display());
    for (key, value) in env {
        let _ = writeln!(cfg, "ENV:{key}={value}");
    }
    install_fixture(dir, name, &cfg)
}

pub(crate) fn repo_fake_bin(rel_script: &str, bin_name: &str) -> PathBuf {
    let cache_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tmp/fake-bins");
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
