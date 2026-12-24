//! Core compiled native fixture helper for integration tests.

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

const FIXTURE_SOURCE: &str = include_str!("fixture_bin.rs");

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

fn fixture_binary() -> &'static Path {
    COMPILED_BIN
        .get_or_init(|| {
            let cache_dir = target_tmp_dir();
            fs::create_dir_all(&cache_dir).expect("create target/tmp for test fixture");
            let bin_path = cache_dir.join(format!("brain-test-fixture-{}", fixture_source_tag()));
            if fs::metadata(&bin_path).is_ok_and(|m| m.is_file() && m.len() > 0) {
                return bin_path;
            }
            let pid = std::process::id();
            let src_path = cache_dir.join(format!("brain-int-fixture-{pid}.rs"));
            let tmp_bin = cache_dir.join(format!("brain-int-fixture-{pid}.bin"));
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

pub fn install_fixture(dir: &Path, name: &str, cfg: &str) -> PathBuf {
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
    if fs::read_to_string(&cfg_path).ok().as_deref() != Some(cfg) {
        let tmp_cfg = dir.join(format!(".{name}.{}.{seq}.cfg.tmp", std::process::id()));
        fs::write(&tmp_cfg, cfg).expect("write fixture cfg");
        let _ = fs::rename(&tmp_cfg, &cfg_path);
    }
    dest
}
