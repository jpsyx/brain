//! Check the ACL that new paths would inherit without creating a probe.
//! A probe denied deletion would itself become permanent debris.

use std::cell::Cell;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, ensure};
use nix::unistd::{AccessFlags, access, geteuid};

// Darwin's access(2) check for reading an ACL, including on a searchable
// directory whose contents we do not need to list.
const READ_SECURITY: AccessFlags = AccessFlags::from_bits_retain(1 << 19);

#[derive(Clone, Copy)]
pub(super) enum FileUse {
    Published,
    Database,
    WitnessAndLock,
    GuardStop,
}

#[derive(Clone, Copy)]
enum Child {
    File(usize),
    Directory(usize),
}

#[derive(Clone, Copy)]
enum Right {
    Read,
    Write,
    Search,
    AddDirectory,
    ReadAttributes,
    ReadSecurity,
    Delete,
    DeleteChild,
}

impl Right {
    // ls describes ACLs on the parent directory, even for file-only rules.
    fn matches(self, name: &str) -> bool {
        match self {
            Self::Read => matches!(name, "list" | "read"),
            Self::Write => matches!(name, "add_file" | "write"),
            Self::Search => matches!(name, "search" | "execute"),
            Self::AddDirectory => matches!(name, "add_subdirectory" | "append"),
            Self::ReadAttributes => name == "readattr",
            Self::ReadSecurity => name == "readsecurity",
            Self::Delete => name == "delete",
            Self::DeleteChild => name == "delete_child",
        }
    }
}

/// Whether the file itself grants deletion. Without this grant the parent
/// must allow child removal, by its own ACL or the owner's mode bits.
pub(super) fn verify(parent: &Path, missing: usize, usage: FileUse) -> Result<bool> {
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
    let file = Child::File(missing + 1);
    let file_grant = require(&entries, file, [Right::Delete])?;
    let metadata = [Right::ReadAttributes, Right::ReadSecurity];
    require(&entries, file, metadata)?;
    match usage {
        // The guard checks the entry's metadata without reading its contents.
        FileUse::GuardStop => {}
        FileUse::Published => {
            require(&entries, file, [Right::Read])?;
        }
        FileUse::Database => {
            require(&entries, file, [Right::Read, Right::Write])?;
        }
        FileUse::WitnessAndLock => {
            // The note and lock inherit the same rules but are opened separately.
            require(&entries, file, [Right::Read])?;
            require(&entries, file, [Right::Write])?;
        }
    }
    for depth in 1..=missing {
        let directory = Child::Directory(depth);
        require(&entries, directory, metadata)?;
        require(&entries, directory, [Right::Search])?;
        if depth == missing {
            require(&entries, directory, [Right::Write])?;
            if !file_grant {
                require(&entries, directory, [Right::DeleteChild])?;
            }
        } else {
            require(&entries, directory, [Right::AddDirectory])?;
        }
    }
    Ok(file_grant)
}

/// Evaluate one Darwin authorization request. A grant ends the search only
/// when it covers the whole request. Until then, a denial of any requested
/// bit wins. With no decision, the new owner's mode permits the operation.
fn require<const N: usize>(
    entries: &[Entry<'_>],
    child: Child,
    rights: [Right; N],
) -> Result<bool> {
    let mut granted = [false; N];
    for entry in entries {
        if !entry.inherited_by(child) {
            continue;
        }
        for (index, right) in rights.iter().enumerate() {
            if let Some(name) = entry.flags.split(',').find(|name| right.matches(name))
                && entry.applies()?
            {
                ensure!(!entry.denied, "inherited permissions deny {name}");
                granted[index] = true;
            }
        }
        if granted.iter().all(|&bit| bit) {
            return Ok(true);
        }
    }
    Ok(false)
}

struct Entry<'a> {
    principal: &'a str,
    applies: Cell<Option<bool>>,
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
            applies: Cell::new(None),
            denied: action == "deny",
            flags,
        })
    }

    fn applies(&self) -> Result<bool> {
        if let Some(value) = self.applies.get() {
            return Ok(value);
        }
        let value = applies_to_user(self.principal)?;
        self.applies.set(Some(value));
        Ok(value)
    }

    fn inherited_by(&self, child: Child) -> bool {
        let has = |flag: &str| self.flags.split(',').any(|f| f == flag);
        let (flag, depth) = match child {
            Child::File(depth) => ("file_inherit", depth),
            Child::Directory(depth) => ("directory_inherit", depth),
        };
        has(flag) && (depth == 1 || (has("directory_inherit") && !has("limit_inherit")))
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
