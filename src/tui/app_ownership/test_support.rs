use crate::tui::App;
use crate::workspace::{WorkspaceContext, WorkspaceId, WorkspaceName};
use std::{path::Path, sync::Arc};

pub(super) fn workspace(home: &Path) -> Arc<WorkspaceContext> {
    Arc::new(
        WorkspaceContext::new(
            home,
            WorkspaceId::new(),
            WorkspaceName::parse("brain").unwrap(),
            home,
            "pablo",
            home,
        )
        .unwrap(),
    )
}

/// Pause between the real judgment poll and its application on the event loop.
pub(in crate::tui) fn poll_refusal(app: &mut App) -> Option<impl Fn(&mut App) + use<>> {
    let watched: Vec<_> = app
        .brain
        .watched_launches()
        .into_iter()
        .filter_map(|(tab, launch)| {
            app.brain
                .admissions()
                .handle_for_tab(tab)
                .map(|handle| (handle, launch))
        })
        .collect();
    let mut checked = app
        .services
        .ownership_work()
        .poll_refusals(&app.context.command().workspace, &watched);
    assert!(checked.len() <= 1, "fixture expects one refused launch");
    checked
        .pop()
        .map(|checked| move |app: &mut App| app.stop_refused_launch(&checked))
}
