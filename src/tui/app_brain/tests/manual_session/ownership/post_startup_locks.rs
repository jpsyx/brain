use super::*;
use crate::agent::SessionStore;
use crate::ownership::handle::Ownership;
use crate::ownership::release::{Released, Target};
use crate::ownership::test_support as owned;
use crate::tui::app_ownership::OwnershipWork;
use crate::tui::modal_state::FlashKind;

mod failures;
mod pending_log;
mod support;
mod switches;
use support::*;

#[test]
fn palette_clear_reaps_post_startup_locks_before_reporting_reuse() {
    for kind in AgentKind::ALL {
        let mut fixture = Fixture::new(kind);
        clear_from_palette(&mut fixture);
        fixture.assert_freed();
        fixture.reopen_saved();
    }
}

#[test]
fn external_release_reuses_saved_session_in_the_same_app() {
    for kind in AgentKind::ALL {
        let mut fixture = Fixture::new(kind);
        assert_eq!(
            fixture
                .mine
                .home()
                .release(&Target::parse(kind, TARGET), &mut |_| true)
                .unwrap(),
            Released::Cleared
        );
        fixture.reopen_saved();
    }
}

#[test]
fn saved_preparation_reaps_after_clearing_the_prior_machine_owner() {
    for kind in AgentKind::ALL {
        let mut fixture = Fixture::new(kind);
        fixture.agent.take();
        fixture.reopen_saved();
    }
}

#[test]
fn maintenance_reaps_post_startup_locks_for_saved_reuse() {
    for kind in AgentKind::ALL {
        let mut fixture = Fixture::new(kind);
        settle_during_maintenance(&mut fixture);
        fixture.assert_freed();
        fixture.reopen_saved();
    }
}

fn clear_from_palette(fixture: &mut Fixture) {
    let stuck = fixture.mine.home().stuck().unwrap().remove(0);
    fixture.app.clear_stuck_session(stuck);
    recovery::tick_until(&mut fixture.app, |app| {
        matches!(app.status.flash(), Some(FlashKind::Info(text))
            if text == "Cleared. The conversation can be opened again.")
    });
}

fn settle_during_maintenance(fixture: &mut Fixture) {
    fixture.agent.take();
    fixture.clock.advance(std::time::Duration::from_secs(30));
    fixture.app.tick_ownership();
    recovery::tick_until(&mut fixture.app, |app| {
        !app.services.ownership_maintenance_pending_for_test()
    });
}
