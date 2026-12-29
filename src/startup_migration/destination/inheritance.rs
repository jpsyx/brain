//! Check the ACL that new paths would inherit without creating a probe.
//! A probe denied deletion would itself become permanent debris.

use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, ensure};
use nix::unistd::{AccessFlags, access, geteuid};

// Darwin's access(2) check for reading an ACL, including on a searchable
// directory whose contents we do not need to list.
const READ_SECURITY: AccessFlags = AccessFlags::from_bits_retain(1 << 19);

pub(super) fn verify(parent: &Path, missing: usize) -> Result<()> {
    access(parent, READ_SECURITY)?;
    // -d reads only the directory, -n prints ACL principals as UUIDs and
    // -q keeps even a path containing newlines on the first line.
    let listing = inspect(Command::new("/bin/ls").args(["-dlneq", "--"]).arg(parent))?;
    let mut lines = listing.lines();
    ensure!(
        lines.next().is_some_and(|line| line.starts_with('d')),
        "cannot inspect destination directory"
    );
    let entries = lines.map(Entry::parse).collect::<Result<Vec<_>>>()?;
    let file_grant = require(&entries, "delete", missing + 1)?;
    for depth in 1..=missing {
        require(&entries, "search", depth)?;
        if depth == missing {
            require(&entries, "add_file", depth)?;
            // An explicit delete grant on the file suffices even when the
            // directory denies removal of children in general.
            if !file_grant {
                require(&entries, "delete_child", depth)?;
            }
        } else {
            require(&entries, "add_subdirectory", depth)?;
        }
    }
    Ok(())
}

/// The first applicable entry decides this right. Return whether it explicitly
/// granted access, so the caller can distinguish that from ordinary mode bits.
fn require(entries: &[Entry<'_>], right: &str, depth: usize) -> Result<bool> {
    for entry in entries {
        if entry.affects(right, depth) && applies_to_user(entry.principal)? {
            ensure!(!entry.denied, "inherited permissions deny {right}");
            return Ok(true);
        }
    }
    Ok(false)
}

struct Entry<'a> {
    principal: &'a str,
    denied: bool,
    flags: &'a str,
}

impl<'a> Entry<'a> {
    fn parse(line: &'a str) -> Result<Self> {
        let error = "cannot read destination ACL";
        let (_, entry) = line.split_once(": ").context(error)?;
        let (principal, rule) = entry.split_once(' ').context(error)?;
        let rule = rule.strip_prefix("inherited ").unwrap_or(rule);
        let (action, flags) = rule.split_once(' ').context(error)?;
        ensure!(matches!(action, "allow" | "deny"), error);
        Ok(Self {
            principal,
            denied: action == "deny",
            flags,
        })
    }

    fn affects(&self, right: &str, depth: usize) -> bool {
        let has = |flag: &str| self.flags.split(',').any(|f| f == flag);
        // Only the temporary file needs delete. Other rights apply to
        // intermediate directories. A limited rule stops at the first child.
        let inherit = if right == "delete" {
            "file_inherit"
        } else {
            "directory_inherit"
        };
        has(right)
            && has(inherit)
            && (depth == 1 || (has("directory_inherit") && !has("limit_inherit")))
    }
}

fn applies_to_user(principal: &str) -> Result<bool> {
    let uid = geteuid().as_raw();
    let membership = || Command::new("/usr/bin/dsmemberutil");
    let id = inspect(membership().args(["getid", "-X", principal]))?;
    if let Some(user) = id.trim().strip_prefix("uid: ") {
        return Ok(user.parse::<u32>().context("cannot identify ACL user")? == uid);
    }
    ensure!(id.starts_with("gid: "), "cannot identify ACL principal");
    let result =
        inspect(membership().args(["checkmembership", "-u", &uid.to_string(), "-X", principal]))?;
    match result.trim() {
        "user is a member of the group" => Ok(true),
        "user is not a member of the group" => Ok(false),
        _ => anyhow::bail!("cannot check ACL group membership"),
    }
}

fn inspect(command: &mut Command) -> Result<String> {
    let output = command.env_clear().env("LC_ALL", "C").output()?;
    ensure!(
        output.status.success() && output.stderr.is_empty(),
        "cannot inspect inherited permissions"
    );
    Ok(String::from_utf8(output.stdout)?)
}
