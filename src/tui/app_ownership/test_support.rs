use crate::tui::App;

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
    let mut checked = app.services.ownership_work().poll_refusals(&watched);
    assert!(checked.len() <= 1, "fixture expects one refused launch");
    checked
        .pop()
        .map(|checked| move |app: &mut App| app.stop_refused_launch(&checked))
}
