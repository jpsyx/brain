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
    use std::os::unix::fs::DirBuilderExt as _;
    let home = temporary.path().join("ownership-home");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .unwrap();
    let ownership =
        crate::ownership::test_support::ownership(&home, "family", true, std::process::id());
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
