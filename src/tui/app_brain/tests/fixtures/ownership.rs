use super::*;

pub(in crate::tui::app_brain::tests) fn test_app_with_ownership(
    temporary: &tempfile::TempDir,
    kind: AgentKind,
) -> (App, crate::ownership::handle::Ownership) {
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(temporary, &cli, kind);
    let ownership = attach_ownership(&mut app, temporary);
    (app, ownership)
}

pub(in crate::tui::app_brain::tests) fn attach_ownership(
    app: &mut App,
    temporary: &tempfile::TempDir,
) -> crate::ownership::handle::Ownership {
    let tui = crate::ownership::test_support::tui("family", true, std::process::id());
    attach_ownership_as(app, temporary, tui)
}

/// Register under the app's own workspace, whose launches a real hook can claim for.
pub(in crate::tui::app_brain::tests) fn test_app_with_claimable_launches(
    temporary: &tempfile::TempDir,
    kind: AgentKind,
) -> (App, crate::ownership::handle::Ownership) {
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(temporary, &cli, kind);
    let mut tui = crate::ownership::test_support::tui("family", true, std::process::id());
    tui.workspace_id = app.context.workspace().id().to_string();
    let ownership = attach_ownership_as(&mut app, temporary, tui);
    (app, ownership)
}

fn attach_ownership_as(
    app: &mut App,
    temporary: &tempfile::TempDir,
    tui: crate::ownership::model::TuiRow,
) -> crate::ownership::handle::Ownership {
    use std::os::unix::fs::DirBuilderExt as _;
    let home = temporary.path().join("ownership-home");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .unwrap();
    let ownership = crate::ownership::handle::Ownership::register(
        crate::ownership::test_support::computer(&home),
        tui,
    )
    .unwrap();
    app.services.set_ownership_work_for_test(
        crate::tui::app_ownership::OwnershipWork::recovered_for_test(Some(ownership.clone())),
    );
    app.services.set_db_ownership_for_test(ownership.clone());
    app.context = app.context.with_ownership_for_test(ownership.clone());
    ownership
}

pub(in crate::tui::app_brain::tests) fn owned_launches(
    temporary: &tempfile::TempDir,
) -> Vec<crate::ownership::model::LaunchRow> {
    crate::ownership::schema::Record::open(
        &temporary.path().join("ownership-home"),
        crate::ownership::test_support::BOOT,
    )
    .unwrap()
    .contents()
    .unwrap()
    .owners
    .into_iter()
    .map(|owner| owner.launch)
    .collect()
}
