use super::BrainPanelState;

pub(crate) const fn exhaust_session_tab_ids(state: &mut BrainPanelState) {
    state.set_next_session_tab_id(u32::MAX);
    state.admissions_mut().set_next_tab_id_for_test(u32::MAX);
}

pub(crate) const fn exhaust_skill_session_tab_ids(state: &mut BrainPanelState) {
    exhaust_session_tab_ids(state);
}

#[allow(dead_code)] // Used by Task 7/10 exhaustion tests.
pub(crate) const fn exhaust_admission_generations(state: &mut BrainPanelState) {
    state.admissions_mut().set_next_generation_for_test(u64::MAX);
}
