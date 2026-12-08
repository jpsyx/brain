//! The engine's configuration for one workspace on this machine.
//!
//! Plan unit M5.1, contract 5.8, clarifications C8 and C12.

use std::io::{self, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use brain_sync::EngineConfig;

use brain_sync::durable::SyncDurably as _;
use crate::sync::config::SyncConfig;
use crate::workspace::WorkspaceContext;

/// Files over this many bytes use the large transfer slots.
pub const LARGE_THRESHOLD: u64 = 8 * 1024 * 1024;

/// The staging directory inside the root, used when the state directory is
/// on another volume (C12). Capture skips `.brain-` names.
pub const ROOT_STAGING: &str = ".brain-sync-staging";

/// Legacy excludes the v2 engine does not take (C8): it makes no conflict
/// copies, and adapters claim the two task tables.
const NOT_CARRIED: [&str; 4] = [
    "*(conflict *)*",
    "*.__brainconflict__*",
    "tasks/tasks.csv",
    "tasks/habits.csv",
];

/// The engine configuration of `workspace` with its `sync` block.
///
/// # Errors
///
/// When `max_size` does not parse, or the machine identity cannot be read
/// or created.
pub fn engine_config(workspace: &WorkspaceContext, sync: &SyncConfig) -> Result<EngineConfig> {
    let paths = workspace.paths();
    let state_dir = paths.sync_v2_dir();
    let root = workspace.root().to_path_buf();
    let id = uuid::Uuid::parse_str(&workspace.id().to_string())
        .context("the workspace UUID is not a UUID")?;
    Ok(EngineConfig {
        workspace: brain_sync::WorkspaceId(id),
        staging_dir: staging_dir(&state_dir, &root, &device),
        hardware: machine_identity(&paths.machine_id_file())?,
        actor: workspace.local_user_id().to_owned(),
        excludes: excludes(sync),
        max_size: max_size(&sync.max_size)?,
        max_delete_percent: sync.max_delete_percent,
        large_threshold: LARGE_THRESHOLD,
        legacy_reuse: false,
        join_base: None,
        log: super::log_sink(),
        root,
        state_dir,
    })
}

/// C8: the legacy `EXCLUDES` without the four the engine does not need,
/// each generated skill directory as `/<dir>/**`, then the user's own.
#[must_use]
pub fn excludes(sync: &SyncConfig) -> Vec<String> {
    crate::sync::args::EXCLUDES
        .iter()
        .filter(|pattern| !NOT_CARRIED.contains(pattern))
        .map(|pattern| (*pattern).to_owned())
        .chain(
            crate::sync::skill_outputs::DIRECTORIES
                .iter()
                .map(|directory| format!("/{directory}/**")),
        )
        .chain(sync.exclude.iter().cloned())
        .collect()
}

/// C12: `<state_dir>/staging` when it is on the root's device, otherwise
/// `<root>/.brain-sync-staging`. A path that does not exist yet has the
/// device of its nearest existing ancestor.
#[must_use]
pub fn staging_dir(
    state_dir: &Path,
    root: &Path,
    device: &dyn Fn(&Path) -> io::Result<u64>,
) -> PathBuf {
    let staging = state_dir.join("staging");
    let nearest = |path: &Path| path.ancestors().find_map(|ancestor| device(ancestor).ok());
    match (nearest(&staging), nearest(root)) {
        (Some(staging_device), Some(root_device)) if staging_device == root_device => staging,
        _ => root.join(ROOT_STAGING),
    }
}

/// The device of `path`.
fn device(path: &Path) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).map(|metadata| metadata.dev())
}

/// `max_size` as bytes, parsed the legacy way: binary multiples, `k`, `m`,
/// `g`, `t` or `p` with an optional `b`, `i` or `ib`, and a fraction.
/// Empty is no limit.
///
/// # Errors
///
/// An unknown unit, a malformed number or an overflow.
pub fn max_size(text: &str) -> Result<Option<u64>> {
    let value = text.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let split = value
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(value.len());
    let (number, suffix) = value.split_at(split);
    let exponent = match suffix.to_ascii_lowercase().as_str() {
        "" | "b" => 0,
        "k" | "kb" | "ki" | "kib" => 1,
        "m" | "mb" | "mi" | "mib" => 2,
        "g" | "gb" | "gi" | "gib" => 3,
        "t" | "tb" | "ti" | "tib" => 4,
        "p" | "pb" | "pi" | "pib" => 5,
        _ => anyhow::bail!("max_size {value:?} has an unsupported unit"),
    };
    let scale = 1024_u64.pow(exponent);
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let whole = whole
        .parse::<u64>()
        .with_context(|| format!("max_size {value:?} is not a number"))?
        .checked_mul(scale)
        .with_context(|| format!("max_size {value:?} is too large"))?;
    let fraction = if fraction.is_empty() {
        0
    } else {
        let denominator = u32::try_from(fraction.len())
            .ok()
            .and_then(|digits| 10_u64.checked_pow(digits))
            .with_context(|| format!("max_size {value:?} has too many decimals"))?;
        fraction
            .parse::<u64>()
            .with_context(|| format!("max_size {value:?} is not a number"))?
            .checked_mul(scale)
            .with_context(|| format!("max_size {value:?} is too large"))?
            / denominator
    };
    Ok(Some(whole.checked_add(fraction).with_context(|| {
        format!("max_size {value:?} is too large")
    })?))
}

/// The machine's hardware identity: `IOPlatformUUID` on macOS,
/// `/etc/machine-id` on Linux, otherwise a UUID created once at `fallback`.
///
/// macOS never falls back to the cached UUID: it differs from the hardware
/// one, so a transient `ioreg` failure would make this Mac look like a clone.
///
/// # Errors
///
/// On macOS, when `ioreg` fails or names no `IOPlatformUUID`. Elsewhere, when
/// the fallback file cannot be read or created.
pub fn machine_identity(fallback: &Path) -> Result<String> {
    let reading = platform_reading();
    // Only a platform without its own source reads the cache, and only when
    // that source gave no identity.
    let cached = match (PLATFORM, &reading) {
        (Platform::Other, Err(reason)) => {
            crate::logging::log(format!(
                "sync v2 config: the platform machine identity is unavailable ({reason}); using the cached identity at {}",
                fallback.display()
            ));
            read_identity(fallback)?
        }
        _ => None,
    };
    match choose_identity(PLATFORM, reading, cached) {
        Ok(Choice::Use(identity)) => Ok(identity),
        Ok(Choice::Create) => {
            crate::logging::log(format!(
                "sync v2 config: creating a machine identity at {}",
                fallback.display()
            ));
            created_identity(fallback)
        }
        Err(message) => {
            crate::logging::log(format!(
                "sync v2 config: no machine identity: {message}"
            ));
            Err(anyhow::anyhow!(message))
        }
    }
}

/// The platform whose identity rules apply.
const PLATFORM: Platform = if cfg!(target_os = "macos") {
    Platform::MacOs
} else {
    Platform::Other
};

/// Which platform's identity rules apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    /// Reads `IOPlatformUUID` and never falls back to the cache.
    MacOs,
    /// Reads `/etc/machine-id` where it can, else uses the cached UUID.
    Other,
}

/// The identity a machine settles on: one to use, or a new one to create.
#[derive(Debug, PartialEq, Eq)]
enum Choice {
    Use(String),
    Create,
}

/// Decides the machine identity from the platform's reading, or the reason
/// there is none, and the cached UUID. A reading always wins. Without one,
/// macOS is refused rather than given the cached UUID, and other platforms
/// use the cache or create one.
fn choose_identity(
    platform: Platform,
    reading: Result<String, String>,
    cached: Option<String>,
) -> Result<Choice, String> {
    match (platform, reading) {
        (_, Ok(identity)) => Ok(Choice::Use(identity)),
        (Platform::MacOs, Err(reason)) => Err(format!(
            "cannot read this Mac's hardware identity (IOPlatformUUID): {reason}. \
             Brain will not use its cached machine id instead, since that id would \
             make this Mac look like a clone and start a new sync replica. Check \
             `/usr/sbin/ioreg -rd1 -c IOPlatformExpertDevice`, then run the command again."
        )),
        (Platform::Other, Err(_)) => Ok(cached.map_or(Choice::Create, Choice::Use)),
    }
}

/// The platform's own answer: `IOPlatformUUID` on macOS, `/etc/machine-id` on
/// Linux, or the reason there is none.
#[cfg(target_os = "macos")]
fn platform_reading() -> Result<String, String> {
    let output = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .map_err(|error| format!("ioreg could not run ({error})"))?;
    if !output.status.success() {
        return Err(format!("ioreg failed ({})", output.status));
    }
    ioreg_platform_uuid(&String::from_utf8_lossy(&output.stdout))
        .ok_or_else(|| "ioreg printed no IOPlatformUUID".to_owned())
}

#[cfg(target_os = "linux")]
fn platform_reading() -> Result<String, String> {
    let text = std::fs::read_to_string("/etc/machine-id")
        .map_err(|error| format!("/etc/machine-id could not be read ({error})"))?;
    let text = text.trim();
    if text.is_empty() {
        return Err("/etc/machine-id is empty".to_owned());
    }
    Ok(text.to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_reading() -> Result<String, String> {
    Err("this platform has no hardware identity source".to_owned())
}

/// The `IOPlatformUUID` in `ioreg` output.
fn ioreg_platform_uuid(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "\"IOPlatformUUID\"" {
            return None;
        }
        let value = value.trim().trim_matches('"');
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// The UUID in `path`, created on first use. Two processes creating it at
/// once agree: each writes a private temporary file and links it into
/// place, and the loser reads the winner's.
fn created_identity(path: &Path) -> Result<String> {
    if let Some(identity) = read_identity(path)? {
        return Ok(identity);
    }
    let directory = path
        .parent()
        .context("the machine identity has no directory")?;
    std::fs::create_dir_all(directory)
        .with_context(|| format!("creating {}", directory.display()))?;
    let candidate = uuid::Uuid::new_v4().to_string();
    let temporary = directory.join(format!(".machine-id-{candidate}"));
    let published = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(candidate.as_bytes())?;
        file.sync_durably()?;
        match std::fs::hard_link(&temporary, path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error.into()),
        }
    })();
    let cleaned = std::fs::remove_file(&temporary);
    published.with_context(|| format!("creating {}", path.display()))?;
    cleaned.with_context(|| format!("removing {}", temporary.display()))?;
    read_identity(path)?.with_context(|| format!("{} is empty", path.display()))
}

/// The UUID stored at `path`, or `None` when there is no file.
fn read_identity(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let text = text.trim();
            uuid::Uuid::parse_str(text)
                .with_context(|| format!("{} does not hold a UUID", path.display()))?;
            Ok(Some(text.to_owned()))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

#[cfg(test)]
mod tests;
