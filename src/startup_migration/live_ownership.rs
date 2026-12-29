//! The ownership record and the hooks that write it.
//!
//! `up` creates this boot's record and installs the hooks that claim
//! conversations. `down` first settles what dead TUIs left behind and stops
//! before changing anything if one conversation is still protected, or if the
//! record was lost and nobody knows what it protected. Then it puts the exact
//! 0.124.0 hooks back and deletes the record last.

use std::path::Path;

use anyhow::{Context as _, Result, bail, ensure};

use super::prompt_free::transition;
use super::{live, session_grant};
use crate::ownership::handle::Home;
use crate::ownership::process::boot_id;
use crate::ownership::schema::{self, Record, RecordError};

/// The managed files 0.124.0 installs that differ from this release's.
const LAST_RELEASE: [(&str, &[u8], bool); 4] = [
    (
        "agent_session_start_hook.py",
        include_bytes!("assets/v0_124_0/agent_session_start_hook.py"),
        true,
    ),
    (
        "agent_session_stop_hook.py",
        include_bytes!("assets/v0_124_0/agent_session_stop_hook.py"),
        true,
    ),
    (
        "receiver_observation_bridge.py",
        include_bytes!("assets/v0_124_0/receiver_observation_bridge.py"),
        true,
    ),
    (
        "pi_brain_extension.ts",
        include_bytes!("assets/v0_124_0/pi_brain_extension.ts"),
        false,
    ),
];

pub(super) fn up(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
    let Some(roots) = session_grant::validate_registry_and_roots(&store, home, true)? else {
        return Ok(());
    };
    session_grant::verify_ready_roots(&roots, home)?;

    // A TUI must open the exact record again before launching. An unavailable
    // record must not block commands that start no agents.
    if !schema::is_present(home)
        && let Err(error) = create_record(home)
    {
        crate::logging::log(format!(
            "startup migration: no ownership record yet: {error:#}"
        ));
    }
    for root in &roots {
        if !session_grant::workspace_hooks_already_current(root) {
            transition::apply_up(root)?;
        }
    }
    Ok(())
}

fn create_record(home: &Path) -> Result<()> {
    Record::open(home, &boot_id()?)?;
    Ok(())
}

pub(super) fn down(home: &Path) -> Result<()> {
    // The direct migration handoff only checks legacy PID files.
    let live = live::scan_live_instances(home)?;
    ensure!(
        live.is_empty(),
        "Brain was not downgraded. Close all Brain TUIs and servers first ({}).",
        live.iter()
            .map(live::LiveInstance::label)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let store = super::active_registry_store(home);
    let roots =
        session_grant::validate_registry_and_roots(&store, home, false)?.unwrap_or_default();
    for root in &roots {
        session_grant::verify_safe_workspace_root(root, home)?;
        transition::verify_workspace_for_downgrade(root)?;
    }

    let computer = schema::is_present(home)
        .then(|| Home::new(home.to_path_buf(), live::lock_held))
        .transpose()
        .context("Brain could not tell when this computer started")?;
    let removal = computer
        .as_ref()
        .map(settle_leftovers)
        .transpose()
        .context("Brain was not downgraded")?;

    for root in &roots {
        let hooks = root.join(".brain/hooks");
        // The old release installs its own hooks on an untouched root.
        if hooks.try_exists()? {
            for (name, bytes, executable) in LAST_RELEASE {
                transition::atomic_write(&hooks.join(name), bytes, executable)
                    .with_context(|| format!("restore {name} in {}", root.display()))?;
            }
        }
    }
    if let Some(removal) = removal {
        removal
            .finish()
            .context("delete Brain's ownership record")?;
    }
    Ok(())
}

fn settle_leftovers(computer: &Home) -> Result<schema::Removal<'_>> {
    // Inspect before taking the writer lock, which can create a missing lock
    // file. A lost or damaged record must stay untouched.
    let record = Record::open_read_only(&computer.path, &computer.boot_id)?;
    if let Some(record) = &record {
        record.validated_contents()?;
    }
    let removal = schema::Removal::prepare(&computer.path, &computer.boot_id)?;
    let Some(record) = record else {
        return Ok(removal);
    };
    let file = record.file.clone();
    drop(record);

    // The guard alone may signal an agent. Recovery waits for proof that
    // every member of the process group stopped.
    let stuck = computer.clear_all()?;
    if !stuck.is_empty() {
        // run_step logs the error chain. Full release addresses belong only
        // in the operator's terminal.
        let theme = crate::theme::Theme::active();
        eprintln!(
            "{}",
            theme.warning("These conversations may still have a running agent.")
        );
        for session in stuck {
            let command = format!("brain server release {}", session.address);
            eprintln!("  {}: {}", session.workspace, theme.accent(&command));
        }
        bail!("Run each command. If it cannot clear one, restart this computer and try again.");
    }
    file.require_current()?;
    let record =
        Record::open_read_only(&computer.path, &computer.boot_id)?.ok_or(RecordError::Lost)?;
    if record.file.identity != file.identity {
        return Err(RecordError::Lost.into());
    }
    let remaining = record.validated_contents()?;
    ensure!(
        remaining.tuis.is_empty() && remaining.owners.is_empty(),
        "A Brain TUI may still be open. Close it and try again."
    );
    Ok(removal)
}
