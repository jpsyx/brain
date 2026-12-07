
#[derive(Debug, Clone, PartialEq, Eq)]
struct RunLogEntry {
    device: u64,
    inode: u64,
    mode: u32,
    hard_links: u64,
    uid: u32,
    gid: u32,
    size: u64,
    modified_seconds: i64,
    modified_nanoseconds: i64,
    changed_seconds: i64,
    changed_nanoseconds: i64,
    bytes: Vec<u8>,
    sha256: [u8; 32],
}

fn run_log_scan_dirs() -> Vec<PathBuf> {
    // Run logs now live in `$HOME/.cache/brain/logs/`; each status test also
    // snapshots the subprocess home tree directly, so scanning the process
    // home logs dir plus `/tmp` keeps the PID observer honest for both the
    // new location and any legacy `/tmp` regression.
    let mut dirs = vec![PathBuf::from("/tmp")];
    if let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) {
        dirs.push(
            PathBuf::from(home)
                .join(".cache")
                .join("brain")
                .join("logs"),
        );
    }
    dirs
}

fn run_log_snapshot() -> BTreeMap<PathBuf, RunLogEntry> {
    run_log_scan_dirs()
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_string_lossy();
            is_brain_run_log_name(&name).then(|| {
                let metadata = std::fs::metadata(&path).expect("run log metadata");
                let bytes = std::fs::read(&path).expect("run log bytes");
                let sha256 = Sha256::digest(&bytes).into();
                (
                    path,
                    RunLogEntry {
                        device: metadata.dev(),
                        inode: metadata.ino(),
                        mode: metadata.mode(),
                        hard_links: metadata.nlink(),
                        uid: metadata.uid(),
                        gid: metadata.gid(),
                        size: metadata.len(),
                        modified_seconds: metadata.mtime(),
                        modified_nanoseconds: metadata.mtime_nsec(),
                        changed_seconds: metadata.ctime(),
                        changed_nanoseconds: metadata.ctime_nsec(),
                        bytes,
                        sha256,
                    },
                )
            })
        })
        .collect()
}

fn is_brain_run_log_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".log") else {
        return false;
    };
    // Current format: `<ts>__<role>__<workspace>__p<pid>[__r<part>]`.
    let parts: Vec<&str> = stem.split("__").collect();
    if parts.len() >= 4
        && parts[0].contains('T')
        && parts[3]
            .strip_prefix('p')
            .is_some_and(|pid| {
                !pid.is_empty() && pid.chars().all(|character| character.is_ascii_digit())
            })
    {
        return true;
    }
    // Legacy `/tmp/<timestamp>-<pid>.log` format.
    let Some((timestamp, pid)) = stem.rsplit_once('-') else {
        return false;
    };
    timestamp.contains('T') && pid.chars().all(|character| character.is_ascii_digit())
}

fn pid_run_logs(
    pid: u32,
    snapshot: &BTreeMap<PathBuf, RunLogEntry>,
) -> BTreeMap<PathBuf, RunLogEntry> {
    let current = format!("__p{pid}");
    let legacy_suffix = format!("-{pid}.log");
    snapshot
        .iter()
        .filter(|(path, _)| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                name.contains(&current) || name.ends_with(&legacy_suffix)
            })
        })
        .map(|(path, entry)| (path.clone(), entry.clone()))
        .collect()
}
