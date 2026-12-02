use std::io;
use std::path::Path;

use super::*;

fn sync(json: &str) -> SyncConfig {
    serde_json::from_str(json).expect("a sync block")
}

#[test]
fn excludes_are_exactly_the_documented_list() {
    let config = sync(r#"{"exclude": ["**/test-data/**", "*.iso"]}"#);

    let expected = [
        ".config/workspace.json",
        ".config/workspace-claims/**",
        ".brain-*",
        "*.brain-triage-*",
        "*.transaction.lock",
        ".git/**",
        ".DS_Store",
        ".cache/**",
        "tasks/SCHEMA.json",
        "tasks/.tasks_next_id",
        "tasks/.habits_next_id",
        "node_modules/**",
        "__pycache__/**",
        "*.pyc",
        ".opencode/package.json",
        ".opencode/package-lock.json",
        ".opencode/bun.lock",
        ".opencode/.gitignore",
        "/.agents/skills/**",
        "/.claude/skills/**",
        "/.codex/skills/**",
        "/.opencode/skills/**",
        "**/test-data/**",
        "*.iso",
    ];
    let actual = excludes(&config);
    assert_eq!(actual, expected);
    for removed in [
        "*(conflict *)*",
        "*.__brainconflict__*",
        "tasks/tasks.csv",
        "tasks/habits.csv",
    ] {
        assert!(
            !actual.iter().any(|pattern| pattern == removed),
            "{removed}"
        );
    }
}

/// A device lookup over a fake mount table: `/cache` and `/work` are their
/// own volumes, everything else is on device 1. Paths that do not exist
/// are refused, as the real lookup refuses them.
fn devices(existing: &'static [&'static str]) -> impl Fn(&Path) -> io::Result<u64> {
    move |path: &Path| {
        if !existing.iter().any(|known| Path::new(known) == path) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        Ok(if path.starts_with("/cache") {
            2
        } else if path.starts_with("/work") {
            3
        } else {
            1
        })
    }
}

#[test]
fn staging_follows_the_device_rule() {
    let state = Path::new("/home/u/.cache/brain/workspaces/id/sync-v2");

    let same = devices(&["/", "/home", "/home/u", "/home/u/brain"]);
    assert_eq!(
        staging_dir(state, Path::new("/home/u/brain"), &same),
        state.join("staging"),
        "the state directory's nearest existing ancestor is on the root's device"
    );

    let other = devices(&["/", "/home", "/home/u", "/work", "/work/brain"]);
    assert_eq!(
        staging_dir(state, Path::new("/work/brain"), &other),
        Path::new("/work/brain/.brain-sync-staging"),
    );

    let cache = Path::new("/cache/brain/sync-v2");
    let existing = devices(&[
        "/",
        "/cache",
        "/cache/brain",
        "/cache/brain/sync-v2",
        "/cache/brain/sync-v2/staging",
        "/home/u/brain",
    ]);
    assert_eq!(
        staging_dir(cache, Path::new("/home/u/brain"), &existing),
        Path::new("/home/u/brain/.brain-sync-staging"),
        "an existing staging directory on another volume is not used"
    );
}

#[test]
fn max_size_parses_like_legacy() {
    assert_eq!(max_size("100M").unwrap(), Some(100 * 1024 * 1024));
    assert_eq!(max_size("1.5g").unwrap(), Some(1024 * 1024 * 1024 * 3 / 2));
    assert_eq!(max_size("2kib").unwrap(), Some(2048));
    assert_eq!(max_size("512").unwrap(), Some(512));
    assert_eq!(max_size("3b").unwrap(), Some(3));
    assert_eq!(max_size("").unwrap(), None);
    assert_eq!(max_size("   ").unwrap(), None);
    assert!(max_size("5x").is_err());
    assert!(max_size("k").is_err());
    assert!(max_size("99999999999999999999p").is_err());
}

#[test]
fn ioreg_output_names_the_platform_uuid() {
    let text = r#"+-o J516sAP  <class IOPlatformExpertDevice, id 0x100000226, registered>
    {
      "IOPlatformSerialNumber" = "FIXTURE01"
      "IOPlatformUUID" = "0A1B2C3D-4E5F-6071-8293-A4B5C6D7E8F9"
      "IOPolledInterface" = "AppleARMWatchdogTimerHibernateHandler is not serializable"
    }
"#;
    assert_eq!(
        ioreg_platform_uuid(text).as_deref(),
        Some("0A1B2C3D-4E5F-6071-8293-A4B5C6D7E8F9")
    );
    assert_eq!(ioreg_platform_uuid("no such key"), None);
    assert_eq!(ioreg_platform_uuid(r#""IOPlatformUUID" = """#), None);
}

#[test]
fn a_created_machine_identity_is_made_once() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("cache/brain/machine-id");

    let first = created_identity(&path).expect("created");
    assert!(uuid::Uuid::parse_str(&first).is_ok(), "{first}");
    assert_eq!(created_identity(&path).expect("read back"), first);
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), first);
    assert_eq!(
        std::fs::read_dir(path.parent().expect("a parent"))
            .expect("the directory")
            .count(),
        1,
        "no temporary file is left behind"
    );
}

#[test]
fn the_engine_config_names_the_workspace_paths() {
    let home = tempfile::tempdir().expect("a home");
    let root = home.path().join("family");
    std::fs::create_dir_all(&root).expect("the root");
    let workspace = WorkspaceContext::new(
        home.path(),
        crate::workspace::WorkspaceId::new(),
        crate::workspace::WorkspaceName::parse("family").expect("a name"),
        &root,
        "pablo",
        home.path(),
    )
    .expect("a context");
    let config = engine_config(
        &workspace,
        &sync(r#"{"max_size": "1k", "max_delete_percent": 30}"#),
    )
    .expect("a config");

    assert_eq!(config.state_dir, workspace.paths().sync_v2_dir());
    assert_eq!(config.staging_dir, config.state_dir.join("staging"));
    assert_eq!(config.root, root);
    assert_eq!(config.actor, "pablo");
    assert_eq!(config.workspace.0.to_string(), workspace.id().to_string());
    assert_eq!(config.max_size, Some(1024));
    assert_eq!(config.max_delete_percent, 30);
    assert_eq!(config.large_threshold, 8 * 1024 * 1024);
    assert!(!config.hardware.is_empty());
}

const HARDWARE: &str = "0A1B2C3D-4E5F-6071-8293-A4B5C6D7E8F9";
const CACHED: &str = "6F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F9";
const MACHINE_ID: &str = "3c9b6e2a9f4d4b7e8c1a0d5e6f7a8b9c";

#[test]
fn a_failed_macos_read_is_an_error_not_the_cached_identity() {
    let refused = choose_identity(
        Platform::MacOs,
        Err("ioreg failed (exit status: 1)".to_owned()),
        Some(CACHED.to_owned()),
    );
    assert!(
        matches!(&refused, Err(message) if message.contains("IOPlatformUUID")
            && message.contains("ioreg failed (exit status: 1)")),
        "{refused:?}"
    );
    let uncached = choose_identity(Platform::MacOs, Err("ioreg could not run".to_owned()), None);
    assert!(
        uncached.is_err(),
        "macOS creates no cached identity either: {uncached:?}"
    );
}

#[test]
fn a_macos_read_is_the_identity_whatever_the_cache_holds() {
    for cached in [Some(CACHED.to_owned()), None] {
        assert_eq!(
            choose_identity(Platform::MacOs, Ok(HARDWARE.to_owned()), cached),
            Ok(Choice::Use(HARDWARE.to_owned()))
        );
    }
}

#[test]
fn other_platforms_fall_back_to_the_cache_and_then_create_one() {
    assert_eq!(
        choose_identity(
            Platform::Other,
            Ok(MACHINE_ID.to_owned()),
            Some(CACHED.to_owned())
        ),
        Ok(Choice::Use(MACHINE_ID.to_owned())),
        "the platform's own id wins over the cache"
    );
    assert_eq!(
        choose_identity(
            Platform::Other,
            Err("/etc/machine-id could not be read".to_owned()),
            Some(CACHED.to_owned())
        ),
        Ok(Choice::Use(CACHED.to_owned()))
    );
    assert_eq!(
        choose_identity(
            Platform::Other,
            Err("/etc/machine-id could not be read".to_owned()),
            None
        ),
        Ok(Choice::Create)
    );
}
