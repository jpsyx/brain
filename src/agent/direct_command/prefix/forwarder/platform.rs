//! Static platform-package and native vendor binary resolution for Node-packaged frontends.
//!
//! Never executes JavaScript or external tools; inspects only characterized
//! static package layouts so swapping the native binary behind a Node shim
//! invalidates cached readiness and fails the pre-spawn binding check.

use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::agent::{
    AgentKind,
    command_probe::CancelToken,
    preflight::{FileIdentity, hash_open_file_identity},
};

use super::{ResolveError, invalid_command, map_resolve_identity_error};

fn codex_platform_package_and_triple() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some(("codex-darwin-arm64", "aarch64-apple-darwin")),
        ("macos", "x86_64") => Some(("codex-darwin-x64", "x86_64-apple-darwin")),
        ("linux", "aarch64") => Some(("codex-linux-arm64", "aarch64-unknown-linux-musl")),
        ("linux", "x86_64") => Some(("codex-linux-x64", "x86_64-unknown-linux-musl")),
        _ => None,
    }
}

fn hash_regular_file(
    kind: AgentKind,
    path: &Path,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<(PathBuf, FileIdentity), ResolveError> {
    let canonical = std::fs::canonicalize(path).map_err(|_| ResolveError::NotFound)?;
    let mut file = File::open(&canonical).map_err(|_| {
        ResolveError::Rejected(invalid_command(
            kind,
            "platform vendor executable cannot be opened",
        ))
    })?;
    let identity = hash_open_file_identity(&mut file, &canonical, deadline, cancel)
        .map_err(|error| map_resolve_identity_error(kind, error))?;
    Ok((canonical, identity))
}

/// Resolve and hash the characterized Codex Node platform package manifest and
/// native `vendor/<triple>/bin/codex` executable when `package_json_path` is an
/// `@openai/codex` package.
pub(super) fn resolve_codex_node_vendor_chain(
    kind: AgentKind,
    package_json_path: &Path,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<Vec<(PathBuf, FileIdentity)>, ResolveError> {
    if kind != AgentKind::Codex {
        return Ok(Vec::new());
    }
    let Some(pkg_root) = package_json_path.parent() else {
        return Ok(Vec::new());
    };
    let Some((platform_pkg, triple)) = codex_platform_package_and_triple() else {
        return Ok(Vec::new());
    };

    // Check nested `<pkg_root>/node_modules/@openai/<platform_pkg>`,
    // hoisted `<pkg_root>/../<platform_pkg>`, and local `<pkg_root>/vendor/<triple>/bin/codex`.
    let candidate_pkg_dirs = [
        pkg_root
            .join("node_modules")
            .join("@openai")
            .join(platform_pkg),
        pkg_root
            .parent()
            .map_or_else(|| pkg_root.join(platform_pkg), |p| p.join(platform_pkg)),
    ];

    let mut matched = Vec::new();
    for dir in &candidate_pkg_dirs {
        let pkg_json = dir.join("package.json");
        let bin_path = dir.join("vendor").join(triple).join("bin").join("codex");
        if pkg_json.is_file() && bin_path.is_file() {
            matched.push((pkg_json, bin_path));
        }
    }

    if matched.len() > 1 {
        let first_bin = std::fs::canonicalize(&matched[0].1).ok();
        let all_same = matched
            .iter()
            .all(|(_, b)| std::fs::canonicalize(b).ok() == first_bin);
        if !all_same {
            return Err(ResolveError::Rejected(invalid_command(
                kind,
                "ambiguous Codex platform vendor packages found",
            )));
        }
    }

    let mut out = Vec::new();
    if let Some((pkg_json, bin_path)) = matched.first() {
        out.push(hash_regular_file(kind, pkg_json, deadline, cancel)?);
        out.push(hash_regular_file(kind, bin_path, deadline, cancel)?);
        return Ok(out);
    }

    // Fallback: `<pkg_root>/vendor/<triple>/bin/codex`
    let fallback_bin = pkg_root
        .join("vendor")
        .join(triple)
        .join("bin")
        .join("codex");
    if fallback_bin.is_file() {
        out.push(hash_regular_file(kind, &fallback_bin, deadline, cancel)?);
    }
    Ok(out)
}
