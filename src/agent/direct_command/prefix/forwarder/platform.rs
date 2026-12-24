//! Static platform-package and native vendor binary resolution for Node-packaged frontends.
//!
//! Never executes JavaScript or external tools; inspects only characterized
//! static package layouts using non-blocking regular-file opens and native
//! executable magic checks so swapping the native binary behind a Node shim
//! invalidates cached readiness and fails the pre-spawn binding check.

use std::{
    fs::OpenOptions,
    io::{Read as _, Seek as _, SeekFrom},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::agent::{
    AgentKind,
    command_probe::CancelToken,
    preflight::{FileIdentity, hash_open_file_identity},
};

use super::{
    ResolveError, has_native_executable_magic, invalid_command, map_resolve_identity_error,
    open_nonblocking_regular,
};

fn codex_platform_package_and_triple() -> Option<(&'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some(("codex-darwin-arm64", "aarch64-apple-darwin")),
        ("macos", "x86_64") => Some(("codex-darwin-x64", "x86_64-apple-darwin")),
        ("linux", "aarch64") => Some(("codex-linux-arm64", "aarch64-unknown-linux-musl")),
        ("linux", "x86_64") => Some(("codex-linux-x64", "x86_64-unknown-linux-musl")),
        _ => None,
    }
}

fn open_nonblocking_data_file(
    kind: AgentKind,
    path: &Path,
) -> Result<(PathBuf, std::fs::File), ResolveError> {
    let canonical = std::fs::canonicalize(path).map_err(|_| ResolveError::NotFound)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits() | nix::fcntl::OFlag::O_NOFOLLOW.bits())
        .open(&canonical)
        .map_err(|_| {
            ResolveError::Rejected(invalid_command(
                kind,
                "platform package manifest cannot be opened safely",
            ))
        })?;
    let meta = file.metadata().map_err(|_| {
        ResolveError::Rejected(invalid_command(
            kind,
            "platform package manifest cannot be inspected",
        ))
    })?;
    if !meta.is_file() {
        return Err(ResolveError::Rejected(invalid_command(
            kind,
            "platform package manifest is not a regular file",
        )));
    }
    Ok((canonical, file))
}

fn hash_native_vendor_binary(
    kind: AgentKind,
    path: &Path,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<(PathBuf, FileIdentity), ResolveError> {
    let canonical = std::fs::canonicalize(path).map_err(|_| ResolveError::NotFound)?;
    let mut file = open_nonblocking_regular(kind, &canonical)?;
    let mut header = [0_u8; 64];
    let mut filled = 0_usize;
    while filled < header.len() {
        match file.read(&mut header[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => {
                return Err(ResolveError::Rejected(invalid_command(
                    kind,
                    "platform vendor executable cannot be read",
                )));
            }
        }
    }
    if !has_native_executable_magic(&header[..filled]) {
        return Err(ResolveError::Rejected(invalid_command(
            kind,
            "platform vendor executable is not a native binary",
        )));
    }
    file.seek(SeekFrom::Start(0)).map_err(|_| {
        ResolveError::Rejected(invalid_command(
            kind,
            "platform vendor executable cannot be rewound",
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
        let (manifest_canon, mut manifest_file) = open_nonblocking_data_file(kind, pkg_json)?;
        let manifest_id =
            hash_open_file_identity(&mut manifest_file, &manifest_canon, deadline, cancel)
                .map_err(|error| map_resolve_identity_error(kind, error))?;
        out.push((manifest_canon, manifest_id));
        out.push(hash_native_vendor_binary(kind, bin_path, deadline, cancel)?);
        return Ok(out);
    }

    let fallback_bin = pkg_root
        .join("vendor")
        .join(triple)
        .join("bin")
        .join("codex");
    if fallback_bin.is_file() {
        out.push(hash_native_vendor_binary(
            kind,
            &fallback_bin,
            deadline,
            cancel,
        )?);
        return Ok(out);
    }
    Err(ResolveError::Rejected(invalid_command(
        kind,
        "Codex Node package is missing its native platform vendor binary",
    )))
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _, time::Duration};

    use super::*;

    fn write_native_stub(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(crate::agent::compiled_fixture::fixture_binary(), path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn resolves_nested_hoisted_fallback_and_rejects_ambiguous_or_non_native_vendor() {
        let Some((platform_pkg, triple)) = codex_platform_package_and_triple() else {
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let cancel = CancelToken::new();

        // 1. Nested layout succeeds.
        let tmp = tempfile::tempdir().unwrap();
        let pkg_root = tmp.path().join("@openai/codex");
        let pkg_json = pkg_root.join("package.json");
        fs::create_dir_all(&pkg_root).unwrap();
        fs::write(&pkg_json, r#"{"name":"@openai/codex"}"#).unwrap();
        let nested_dir = pkg_root.join("node_modules/@openai").join(platform_pkg);
        fs::create_dir_all(&nested_dir).unwrap();
        fs::write(nested_dir.join("package.json"), r#"{"name":"platform"}"#).unwrap();
        write_native_stub(&nested_dir.join("vendor").join(triple).join("bin/codex"));

        let chain =
            resolve_codex_node_vendor_chain(AgentKind::Codex, &pkg_json, deadline, &cancel)
                .expect("nested vendor resolves");
        assert_eq!(chain.len(), 2);

        // 2. Adding a distinct hoisted package triggers ambiguity refusal.
        let hoisted_dir = tmp.path().join("@openai").join(platform_pkg);
        fs::create_dir_all(&hoisted_dir).unwrap();
        fs::write(hoisted_dir.join("package.json"), r#"{"name":"hoisted"}"#).unwrap();
        write_native_stub(&hoisted_dir.join("vendor").join(triple).join("bin/codex"));
        assert!(
            resolve_codex_node_vendor_chain(AgentKind::Codex, &pkg_json, deadline, &cancel)
                .is_err(),
            "ambiguous nested + hoisted packages must be refused"
        );

        // 3. Removing nested leaves hoisted working.
        fs::remove_dir_all(&nested_dir).unwrap();
        let chain_hoisted =
            resolve_codex_node_vendor_chain(AgentKind::Codex, &pkg_json, deadline, &cancel)
                .expect("hoisted vendor resolves");
        assert_eq!(chain_hoisted.len(), 2);

        // 4. Non-native vendor binary is rejected.
        let hoisted_bin = hoisted_dir.join("vendor").join(triple).join("bin/codex");
        fs::write(&hoisted_bin, "#!/bin/sh\necho fake\n").unwrap();
        fs::set_permissions(&hoisted_bin, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            resolve_codex_node_vendor_chain(AgentKind::Codex, &pkg_json, deadline, &cancel)
                .is_err(),
            "non-native vendor script must be rejected"
        );

        // 5. Fallback `<pkg_root>/vendor/<triple>/bin/codex` resolves when platform pkg absent.
        fs::remove_dir_all(&hoisted_dir).unwrap();
        write_native_stub(&pkg_root.join("vendor").join(triple).join("bin/codex"));
        let chain_fallback =
            resolve_codex_node_vendor_chain(AgentKind::Codex, &pkg_json, deadline, &cancel)
                .expect("fallback vendor resolves");
        assert_eq!(chain_fallback.len(), 1);

        // 6. Missing vendor binary in a recognized @openai/codex package MUST fail closed.
        fs::remove_dir_all(pkg_root.join("vendor")).unwrap();
        assert!(
            resolve_codex_node_vendor_chain(AgentKind::Codex, &pkg_json, deadline, &cancel)
                .is_err(),
            "recognized @openai/codex package with no vendor binary must fail closed"
        );
    }
}
