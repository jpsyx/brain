use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Parser as _;

use super::{capability_for, is_pre_guard_escape_hatch, should_bypass_startup_for_status};
use crate::workspace::{
    BootstrapContext, CommandContext, Invocation, RegistryStore, WorkspaceContext, WorkspaceId,
    WorkspaceName,
};

#[test]
fn dispatch_rejects_bootstrap_capabilities_for_the_wrong_policy() {
    let store = RegistryStore::from_path(PathBuf::from("/tmp/registry.json"));
    let ready = BootstrapContext::Ready(CommandContext::for_test(
        Arc::new(
            WorkspaceContext::new(
                Path::new("/home/tester"),
                WorkspaceId::parse("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b").unwrap(),
                WorkspaceName::parse("brain").unwrap(),
                Path::new("/brains/brain"),
                "tester",
                Path::new("/"),
            )
            .unwrap(),
        ),
        RegistryStore::from_path(PathBuf::from("/tmp/ready.json")),
        "tester",
    ));

    let ordinary_error =
        capability_for(Invocation::Config, &BootstrapContext::RegistryOnly(store)).unwrap_err();
    let registry_error =
        capability_for(Invocation::WorkspaceCreate, &BootstrapContext::None).unwrap_err();
    let ready_for_registry_error = capability_for(Invocation::WorkspaceCreate, &ready).unwrap_err();
    let none_error = capability_for(
        Invocation::Help,
        &BootstrapContext::RegistryOnly(RegistryStore::from_path(PathBuf::from("/tmp/help.json"))),
    )
    .unwrap_err();

    assert!(ordinary_error.to_string().contains("ready workspace"));
    assert!(registry_error.to_string().contains("workspace registry"));
    assert!(
        ready_for_registry_error
            .to_string()
            .contains("workspace registry")
    );
    assert!(none_error.to_string().contains("no workspace capability"));
}

#[test]
fn killall_and_server_status_bypass_pending_migration_gate() {
    let killall = crate::cli::Cli::try_parse_from(["brain", "killall"]).unwrap();
    let status = crate::cli::Cli::try_parse_from(["brain", "server", "status"]).unwrap();
    assert!(is_pre_guard_escape_hatch(&killall));
    assert!(is_pre_guard_escape_hatch(&status));
}

#[test]
fn server_run_and_ordinary_commands_do_not_bypass_gate() {
    let server_run = crate::cli::Cli::try_parse_from([
        "brain",
        "server",
        "run",
        "--generation",
        "57b162df-983a-45c3-ac7e-bad94eb27a99",
        "--port",
        "8787",
    ])
    .unwrap();
    let workspace_list = crate::cli::Cli::try_parse_from(["brain", "workspace", "list"]).unwrap();
    let bare = crate::cli::Cli::try_parse_from(["brain"]).unwrap();
    assert!(!is_pre_guard_escape_hatch(&server_run));
    assert!(!is_pre_guard_escape_hatch(&workspace_list));
    assert!(!is_pre_guard_escape_hatch(&bare));
}

#[test]
fn status_bypasses_startup_only_when_pending_or_install_locked() {
    assert!(!should_bypass_startup_for_status(false, true));
    assert!(should_bypass_startup_for_status(true, true));
    assert!(should_bypass_startup_for_status(false, false));
    assert!(should_bypass_startup_for_status(true, false));
}
