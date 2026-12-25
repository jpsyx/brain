use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::process::{Command, Stdio};

use super::*;

fn spec(state_dir: &Path, env: Vec<(String, String)>) -> Option<DaemonSpec> {
    let Some(rclone) = find_rclone() else {
        eprintln!("skipping: rclone not on PATH");
        return None;
    };
    Some(DaemonSpec {
        rclone,
        env,
        fs: state_dir.join("remote").to_str()?.to_owned(),
        legacy_fs: None,
        state_dir: state_dir.join("state"),
        log: crate::log::noop_sink(),
    })
}

fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn the_socket_path_stays_under_the_limit() {
    let state_dir = PathBuf::from(format!("/{}", "s".repeat(199)));
    let short = socket_path(Path::new("/var/folders/ab/cd/T"), &state_dir);
    let text = short.to_str().expect("UTF-8");
    assert!(text.len() <= 100, "{text}");
    assert!(
        text.starts_with("/var/folders/ab/cd/T/brain-rcd-"),
        "{text}"
    );
    assert!(text.ends_with("/rcd.sock"), "{text}");

    let long_temp = PathBuf::from(format!("/{}", "t".repeat(120)));
    let fallback = socket_path(&long_temp, &state_dir);
    let text = fallback.to_str().expect("UTF-8");
    assert!(text.len() <= 100, "{text}");
    assert!(text.starts_with("/tmp/brain-rcd-"), "{text}");

    let other = socket_path(Path::new("/var/folders/ab/cd/T"), Path::new("/other"));
    assert_ne!(short, other, "each state directory has its own socket");
}

#[test]
fn credentials_are_not_in_the_child_arguments() {
    let secret = "s3cr3t-application-key";
    let spec = DaemonSpec {
        rclone: PathBuf::from("rclone"),
        env: vec![
            ("RCLONE_CONFIG_BRAIN_TYPE".to_owned(), "b2".to_owned()),
            ("RCLONE_CONFIG_BRAIN_KEY".to_owned(), secret.to_owned()),
        ],
        fs: "BRAIN:bucket/brain-sync-v2".to_owned(),
        legacy_fs: None,
        state_dir: PathBuf::from("/state"),
        log: crate::log::noop_sink(),
    };
    let command = command(
        &spec,
        Path::new("/tmp/brain-rcd-x/rcd.sock"),
        &spec.state_dir,
    );
    let args: Vec<&OsStr> = command.get_args().collect();
    assert_eq!(args.first().copied(), Some(OsStr::new("rcd")));
    for (_, value) in &spec.env {
        assert!(
            args.iter()
                .all(|arg| !arg.to_string_lossy().contains(value.as_str())),
            "{value} leaked into {args:?}"
        );
    }
    assert!(command.get_envs().any(|pair| pair
        == (
            OsStr::new("RCLONE_CONFIG_BRAIN_KEY"),
            Some(OsStr::new(secret))
        )));
}

#[test]
fn dropping_it_stops_the_child() {
    let dir = tempfile::tempdir().expect("scratch");
    let Some(spec) = spec(dir.path(), Vec::new()) else {
        return;
    };
    let daemon = RcloneDaemon::start(spec).expect("start");
    let pid = daemon.child.id();
    let socket_dir = daemon
        .socket
        .parent()
        .expect("a socket directory")
        .to_path_buf();
    assert!(alive(pid), "the child runs while the daemon lives");
    assert_eq!(
        daemon.rc_raw("rc/noop", &serde_json::json!({})),
        Ok(serde_json::json!({}))
    );
    drop(daemon);
    assert!(!alive(pid), "the child has exited");
    assert!(!socket_dir.exists(), "the socket directory is gone");
}

#[test]
fn a_socket_directory_with_another_mode_is_refused() {
    let dir = tempfile::tempdir().expect("scratch");
    let Some(spec) = spec(dir.path(), Vec::new()) else {
        return;
    };
    fs::create_dir_all(&spec.state_dir).expect("state");
    let state_dir = std::path::absolute(&spec.state_dir).expect("absolute");
    let socket = socket_path(&std::env::temp_dir(), &state_dir);
    let socket_dir = socket.parent().expect("parent");
    let _ = fs::remove_dir_all(socket_dir);
    fs::DirBuilder::new()
        .mode(0o755)
        .create(socket_dir)
        .expect("a wide socket directory");
    fs::set_permissions(socket_dir, fs::Permissions::from_mode(0o755)).expect("chmod");
    let refused = RcloneDaemon::start(spec);
    fs::remove_dir_all(socket_dir).expect("clean up");
    assert!(matches!(refused, Err(RemoteError::Other(_))), "{refused:?}");
}

/// True while `pid` runs. A zombie, which a leaked child becomes once it
/// exits, has stopped.
fn running(pid: u32) -> bool {
    Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|out| {
            let stat = String::from_utf8_lossy(&out.stdout);
            let stat = stat.trim();
            !stat.is_empty() && !stat.starts_with('Z')
        })
}

#[test]
fn starting_over_a_live_socket_quits_the_old_daemon() {
    let dir = tempfile::tempdir().expect("scratch");
    let Some(spec) = spec(dir.path(), Vec::new()) else {
        return;
    };
    let old = RcloneDaemon::start(spec.clone()).expect("start the old daemon");
    let old_pid = old.child.id();
    // A crashed owner never drops its daemon.
    std::mem::forget(old);

    let new = RcloneDaemon::start(spec).expect("start over the old socket");
    let deadline = Instant::now() + Duration::from_secs(30);
    while running(old_pid) && Instant::now() < deadline {
        thread::sleep(POLL);
    }
    let orphaned = running(old_pid);
    if orphaned {
        let _ = Command::new("kill").arg(old_pid.to_string()).status();
    }
    assert!(!orphaned, "the old daemon was left running");
    assert_eq!(
        new.rc_raw("rc/noop", &serde_json::json!({})),
        Ok(serde_json::json!({}))
    );
}

/// An `rclone` wrapper whose first run plays a killed owner's daemon that was
/// still starting: it starts a real daemon on the socket and exits 1, the way
/// a new daemon does when that late daemon binds first. Later runs are the
/// real `rclone`.
fn late_squatter_rclone(dir: &Path, real: &Path) -> PathBuf {
    let script = dir.join("rclone");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             here=$(dirname \"$0\")\n\
             if [ -e \"$here/squatted\" ]; then exec '{real}' \"$@\"; fi\n\
             touch \"$here/squatted\"\n\
             socket=${{3#unix://}}\n\
             '{real}' \"$@\" &\n\
             echo $! > \"$here/squatter.pid\"\n\
             for _ in $(seq 100); do [ -S \"$socket\" ] && exit 1; sleep 0.05; done\n\
             exit 1\n",
            real = real.display()
        ),
    )
    .expect("write the wrapper");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    script
}

#[test]
fn a_daemon_that_binds_the_socket_during_start_is_quit_and_start_retries() {
    let dir = tempfile::tempdir().expect("scratch");
    let Some(mut spec) = spec(dir.path(), Vec::new()) else {
        return;
    };
    spec.rclone = late_squatter_rclone(dir.path(), &spec.rclone);

    let started = RcloneDaemon::start(spec);
    let squatter: u32 = fs::read_to_string(dir.path().join("squatter.pid"))
        .expect("the wrapper started a squatter")
        .trim()
        .parse()
        .expect("a pid");
    let deadline = Instant::now() + Duration::from_secs(10);
    while running(squatter) && Instant::now() < deadline {
        thread::sleep(POLL);
    }
    let orphaned = running(squatter);
    if orphaned {
        let _ = Command::new("kill").arg(squatter.to_string()).status();
    }
    let daemon = started.expect("start retries past the late daemon");
    assert!(!orphaned, "the late daemon was left running");
    assert_eq!(
        daemon.rc_raw("rc/noop", &serde_json::json!({})),
        Ok(serde_json::json!({}))
    );
}

#[test]
fn a_child_that_exited_while_starting_is_not_signalled() {
    let dir = tempfile::tempdir().expect("scratch");
    let Some(mut spec) = spec(dir.path(), Vec::new()) else {
        return;
    };
    spec.rclone = PathBuf::from("/usr/bin/false");
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&lines);
    spec.log = std::sync::Arc::new(move |line: &str| {
        sink.lock().expect("the log").push(line.to_owned());
    });

    let started = RcloneDaemon::start(spec);

    assert!(started.is_err(), "false is not a daemon");
    let lines = lines.lock().expect("the log").join("\n");
    assert!(lines.contains("exited status="), "{lines}");
    assert!(!lines.contains("stopping pid="), "{lines}");
}

#[test]
fn remote_counts_tracks_remote_calls_and_downloads_not_local_queries() {
    let dir = tempfile::tempdir().expect("scratch");
    let Some(spec) = spec(dir.path(), Vec::new()) else {
        return;
    };
    fs::create_dir_all(&spec.fs).expect("remote dir");
    let daemon = RcloneDaemon::start(spec).expect("start");
    assert_eq!(
        daemon.remote_counts(),
        crate::remote::RemoteCounts::default()
    );

    let _ = daemon.generation().expect("generation");
    assert_eq!(
        daemon.remote_counts(),
        crate::remote::RemoteCounts::default(),
        "local daemon queries do not count as remote calls"
    );

    let _ = daemon.list("heads").expect("list");
    assert_eq!(
        daemon.remote_counts(),
        crate::remote::RemoteCounts {
            calls: 1,
            downloads: 0,
        }
    );

    let src = dir.path().join("src.txt");
    fs::write(&src, b"hello").expect("write");
    let job = daemon
        .start_put(&src, "notes/hello.txt", PutMode::Overwrite)
        .expect("put");
    while matches!(daemon.job(job).expect("job"), JobState::Running { .. }) {
        thread::sleep(POLL);
    }
    assert_eq!(
        daemon.remote_counts(),
        crate::remote::RemoteCounts {
            calls: 2,
            downloads: 0,
        },
        "job polls do not count as remote calls"
    );

    let dest = dir.path().join("got.txt");
    let job = daemon.start_get("notes/hello.txt", &dest).expect("get");
    while matches!(daemon.job(job).expect("job"), JobState::Running { .. }) {
        thread::sleep(POLL);
    }
    assert_eq!(
        daemon.remote_counts(),
        crate::remote::RemoteCounts {
            calls: 3,
            downloads: 1,
        }
    );
}
