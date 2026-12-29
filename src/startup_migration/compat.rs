//! Compatibility epoch contract and pure install-mode planning.

use super::version::Version;

/// Monotonic compatibility epoch for coexisting live Brain TUIs, shared servers,
/// and newly launched CLI invocations.
///
/// Bump ONLY when an older live TUI or shared server cannot safely coexist with
/// the new binary's migrations, `state.db` schema, control socket protocol,
/// workspace/user registry schemas, or managed skill package format.
pub const RUNTIME_COMPAT_EPOCH: u32 = 5;

/// Whether an install operation moves forward/in-place or reverts to an older version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallDirection {
    FreshOrUpgrade,
    Downgrade,
}

/// Minimal view of a live Brain process needed to evaluate install compatibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompatSubject {
    pub(crate) label: String,
    pub(crate) compat_epoch: u32,
}

/// Action the installer takes after checking direction, live processes, and pending state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstallPlan {
    /// Run migrations, refresh workspace skills, and publish binary now.
    ApplyNow,
    /// Breaking forward upgrade with incompatible live TUI(s): skip live state
    /// mutations, write/update `pending.json`, and publish the binary now.
    DeferMigrationsAndPublish { blocking: Vec<CompatSubject> },
    /// Downgrade refused because live processes exist or pending migrations
    /// have not settled.
    RefuseDowngrade { reason: String },
}

#[must_use]
pub(super) fn install_direction(
    from: Option<Version>,
    coordinator: Version,
    to: Version,
) -> InstallDirection {
    if to < coordinator || from.is_some_and(|from| from > to) {
        InstallDirection::Downgrade
    } else {
        InstallDirection::FreshOrUpgrade
    }
}

/// Returns whether a running process at `instance_epoch` can coexist with `target_epoch`.
#[must_use]
pub(crate) const fn instance_compatible_with(instance_epoch: u32, target_epoch: u32) -> bool {
    target_epoch <= 1 || instance_epoch >= target_epoch
}

pub(super) fn pending_downgrade_reason(from: &str, to: &str) -> String {
    format!(
        "pending migrations ({from} -> {to}) have not settled. Close open Brain TUIs and run any Brain command to finish settling before downgrading"
    )
}

/// Decides whether an install applies immediately, defers breaking migrations, or refuses a downgrade.
#[must_use]
pub(crate) fn decide_install_plan(
    direction: InstallDirection,
    required_epoch: u32,
    live_subjects: &[CompatSubject],
    existing_pending_epoch: Option<(String, String, u32)>,
) -> InstallPlan {
    match direction {
        InstallDirection::Downgrade => {
            if let Some((from, to, _)) = existing_pending_epoch {
                return InstallPlan::RefuseDowngrade {
                    reason: pending_downgrade_reason(&from, &to),
                };
            }
            if !live_subjects.is_empty() {
                let names: Vec<&str> = live_subjects
                    .iter()
                    .map(|subject| subject.label.as_str())
                    .collect();
                return InstallPlan::RefuseDowngrade {
                    reason: format!("Close Brain TUIs before downgrading ({})", names.join(", ")),
                };
            }
            InstallPlan::ApplyNow
        }
        InstallDirection::FreshOrUpgrade => {
            let effective_epoch = existing_pending_epoch
                .map_or(required_epoch, |(_, _, pending_epoch)| {
                    pending_epoch.max(required_epoch)
                });
            let blocking: Vec<CompatSubject> = live_subjects
                .iter()
                .filter(|subject| !instance_compatible_with(subject.compat_epoch, effective_epoch))
                .cloned()
                .collect();
            if blocking.is_empty() {
                InstallPlan::ApplyNow
            } else {
                InstallPlan::DeferMigrationsAndPublish { blocking }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject(label: &str, compat_epoch: u32) -> CompatSubject {
        CompatSubject {
            label: label.to_owned(),
            compat_epoch,
        }
    }

    #[test]
    fn runtime_compat_epoch_matches_pinned_subsystem_contract_versions() {
        assert_eq!(
            crate::server::control::CONTROL_PROTOCOL_VERSION,
            4,
            "control protocol changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::state::CURRENT_SCHEMA_VERSION,
            14,
            "state.db schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::workspace::REGISTRY_SCHEMA_VERSION,
            5,
            "workspace registry schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::users::USERS_SCHEMA_VERSION,
            1,
            "users schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::tasks::schema::TASK_SCHEMA_VERSION,
            2,
            "task schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::skills::install_transaction::InstallVersion::current().compatibility_revision,
            2,
            "skill compatibility revision changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            super::super::skill_refresh::current_profile_schema(),
            2,
            "skill manifest schema version changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(RUNTIME_COMPAT_EPOCH, 5);
    }

    #[test]
    fn direction_distinguishes_fresh_upgrade_reinstall_and_downgrade() {
        let older_version = Version::new(0, 101, 0);
        let current_version = Version::new(0, 114, 0);
        let newer_version = Version::new(0, 114, 1);
        assert_eq!(
            install_direction(None, current_version, current_version),
            InstallDirection::FreshOrUpgrade
        );
        assert_eq!(
            install_direction(Some(current_version), current_version, current_version),
            InstallDirection::FreshOrUpgrade
        );
        assert_eq!(
            install_direction(Some(current_version), newer_version, newer_version),
            InstallDirection::FreshOrUpgrade
        );
        assert_eq!(
            install_direction(Some(newer_version), newer_version, current_version),
            InstallDirection::Downgrade
        );
        assert_eq!(
            install_direction(None, current_version, older_version),
            InstallDirection::Downgrade
        );
    }

    #[test]
    fn epoch_one_is_compatible_with_legacy_zero_and_epoch_two_blocks_both() {
        assert!(instance_compatible_with(0, 1));
        assert!(instance_compatible_with(1, 1));
        assert!(!instance_compatible_with(0, 2));
        assert!(!instance_compatible_with(1, 2));
        assert!(instance_compatible_with(2, 2));
        assert!(instance_compatible_with(3, 2));
    }

    #[test]
    fn same_epoch_upgrade_applies_live_even_with_open_tuis() {
        let live = vec![
            subject("TUI brain (pid 10)", 1),
            subject("server (pid 20)", 1),
        ];
        assert_eq!(
            decide_install_plan(InstallDirection::FreshOrUpgrade, 1, &live, None),
            InstallPlan::ApplyNow
        );
    }

    #[test]
    fn breaking_upgrade_defers_when_old_epoch_tui_is_live() {
        let live = vec![subject("TUI brain (pid 10)", 1)];
        assert_eq!(
            decide_install_plan(InstallDirection::FreshOrUpgrade, 2, &live, None),
            InstallPlan::DeferMigrationsAndPublish {
                blocking: vec![subject("TUI brain (pid 10)", 1)],
            }
        );
    }

    #[test]
    fn chained_upgrade_keeps_deferring_under_existing_pending_epoch() {
        let live = vec![subject("TUI brain (pid 10)", 1)];
        assert_eq!(
            decide_install_plan(
                InstallDirection::FreshOrUpgrade,
                1,
                &live,
                Some(("0.114.0".into(), "0.115.0".into(), 2)),
            ),
            InstallPlan::DeferMigrationsAndPublish {
                blocking: vec![subject("TUI brain (pid 10)", 1)],
            }
        );
    }

    #[test]
    fn downgrade_refuses_live_processes_and_unsettled_pending_migrations() {
        let live = vec![subject("TUI brain (pid 10)", 1)];
        assert!(matches!(
            decide_install_plan(InstallDirection::Downgrade, 1, &live, None),
            InstallPlan::RefuseDowngrade { .. }
        ));
        assert!(matches!(
            decide_install_plan(
                InstallDirection::Downgrade,
                1,
                &[],
                Some(("0.114.0".into(), "0.115.0".into(), 2)),
            ),
            InstallPlan::RefuseDowngrade { .. }
        ));
        assert_eq!(
            decide_install_plan(InstallDirection::Downgrade, 1, &[], None),
            InstallPlan::ApplyNow
        );
    }
}
