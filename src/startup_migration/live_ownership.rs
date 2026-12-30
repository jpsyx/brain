//! The ownership record and the hooks that write it.
//!
//! `up` creates this boot's record and installs the hooks that claim
//! conversations. `down` first settles what dead TUIs left behind and stops
//! before changing anything if one conversation is still protected, or if the
//! record was lost and nobody knows what it protected. Then it puts the exact
//! 0.124.0 hooks back and deletes the record last.

#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::{Context as _, Result, bail, ensure};

use super::prompt_free::transition;
use super::ready_roots::{RESTORE_HOOKS, verify_ready_roots, verify_safe_workspace_root};
use super::{destination, live, session_grant};
use crate::ownership::decision::{AgentLife, TuiLife};
use crate::ownership::handle::Home;
use crate::ownership::process::boot_id;
use crate::ownership::recovery::{Reach, sweep_snapshot};
use crate::ownership::schema::{self, Record, RecordError, RecordFile};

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
    let install = verify_ready_roots(&roots, home, false)?;

    // A TUI must open the exact record again before launching. An unavailable
    // record must not block commands that start no agents.
    if let Err(error) = create_record(home) {
        crate::logging::log(format!(
            "startup migration: no ownership record yet: {error:#}"
        ));
    }
    for root in install {
        transition::apply_up(root)?;
    }
    Ok(())
}

fn create_record(home: &Path) -> Result<()> {
    let boot = boot_id()?;
    let retry = schema::is_present(home)?;
    if retry && !Record::interrupted_creation(home, &boot)? {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        // A failed first write must leave creation retryable on the next start.
        destination::verify_creation(
            &schema::witness_path(home, &boot),
            &schema::witness_lock_path(home),
            &schema::record_path(home, &boot),
        )?;
    }
    if retry {
        Record::resume_creation(home, &boot)?;
    } else {
        Record::open(home, &boot)?;
    }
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
        verify_safe_workspace_root(root, home, RESTORE_HOOKS)?;
        transition::verify_before_restore(root)?;
        let hooks = root.join(".brain/hooks");
        if hooks.try_exists()? {
            for (name, bytes, executable) in LAST_RELEASE {
                transition::verify_write(&hooks.join(name), bytes, executable)?;
            }
        }
    }

    let computer = schema::is_present(home)
        .context("Brain was not downgraded")?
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

fn verify_removal(computer: &Home) -> Result<()> {
    let notes = schema::witness_dir(&computer.path);
    destination::verify_removal_tree(&schema::ownership_dir(&computer.path))
        .context("cannot remove the ownership record directory")?;
    destination::verify_removal_tree(&notes)
        .context("cannot remove the ownership witness directory")?;
    if notes.try_exists()? {
        destination::verify_replacement(&schema::witness_path(&computer.path, &computer.boot_id))
            .context("cannot mark ownership removal in progress")?;
    }
    Ok(())
}

fn settle_leftovers(computer: &Home) -> Result<schema::Removal<'_>> {
    let held = schema::Removal::lock_existing(&computer.path, &computer.boot_id)?;
    let record = Record::open_read_only(&computer.path, &computer.boot_id)?;
    verify_removal(computer)?;
    let prepare = || -> Result<_> {
        let removal = schema::Removal::prepare(&computer.path, &computer.boot_id)?;
        verify_removal(computer)?;
        Ok(removal)
    };
    let Some(record) = record else {
        if let Some(removal) = held {
            return Ok(removal);
        }
        let removal = prepare()?;
        ensure!(
            Record::open_read_only(&computer.path, &computer.boot_id)?.is_none(),
            "The ownership record changed during downgrade. Try again."
        );
        return Ok(removal);
    };
    recover(computer, &record)?;
    let file = record.file.clone();
    drop(record);
    // A refusal must not recreate a missing lock. If it was missing, check
    // before creating it and again under the lock that spans the restore.
    let removal = if let Some(removal) = held {
        removal
    } else {
        require_empty(computer, &file)?;
        prepare()?
    };
    require_empty(computer, &file)?;
    Ok(removal)
}

fn recover(computer: &Home, record: &Record) -> Result<()> {
    let contents = record.validated_contents()?;
    if contents.tuis.is_empty() {
        return Ok(());
    }
    destination::verify_recovery_journal(&record.file.path.with_extension("db-journal"))
        .context("cannot use and remove the ownership recovery journal")?;
    let judge = computer.judge();
    let mut owners = Vec::with_capacity(contents.owners.len());
    for owner in contents.owners {
        let reach = if judge.tui(&owner.tui) == TuiLife::Gone
            && judge.agent(&owner) == AgentLife::Running
        {
            if let Some(path) = judge.guards.missing_request(&owner.launch.launch_nonce)? {
                destination::verify_guard_request(&path)
                    .context("cannot create and remove an agent guard stop request")?;
            }
            Reach::StopIdentified
        } else {
            Reach::ClearStopped
        };
        owners.push((owner, reach));
    }
    let mut writable = record
        .reopen_for_recovery(&computer.path, &computer.boot_id)?
        .context("The ownership record is read-only. Restore write access and try again.")?;

    // The guard alone may signal an agent. Recovery waits for proof that
    // every member of the process group stopped.
    sweep_snapshot(&mut writable, &judge, owners, &contents.tuis)?;
    let stuck = computer.stuck()?;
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
    Ok(())
}

fn require_empty(computer: &Home, file: &RecordFile) -> Result<()> {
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
    Ok(())
}
