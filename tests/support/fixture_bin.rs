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
    let mut auth_status_file = None::<String>;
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
                "AUTH_STATUS_FILE" => auth_status_file = Some(val.to_owned()),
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
        if let (Ok(cur), Ok(expected)) = (
            env::current_dir().and_then(fs::canonicalize),
            fs::canonicalize(root),
        ) {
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
    if args.as_slice() == ["auth", "status", "--json"] {
        if let Some(path) = auth_status_file {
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
        let _ = fs::write(
            PathBuf::from(dir).join(std::process::id().to_string()),
            args.join(" "),
        );
    }
    if sleep_ms > 0 {
        thread::sleep(Duration::from_millis(sleep_ms));
    }
    exit(default_exit);
}
