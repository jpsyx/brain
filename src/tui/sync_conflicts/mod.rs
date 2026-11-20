//! The "Review sync conflicts" overlay (plan unit M5.4): a captive list of a
//! v2 workspace's open conflicts where the user restores another version or
//! keeps the current one, through the requests the CLI's conflict commands
//! make.

mod draw;
mod model;

pub(crate) use draw::draw;
pub(crate) use model::ConflictReview;

use crate::tui::App;
use crate::tui::overlay::{Overlay, close_overlay};

use self::model::ReviewKey;

/// Keys for the conflict overlay. Captive while open.
pub(crate) fn handle_key(app: &mut App, k: &crossterm::event::KeyEvent) {
    let Some(Overlay::SyncConflicts(review)) = app.overlay.as_mut() else {
        return;
    };
    match review.key(k.code) {
        ReviewKey::Stay => {}
        ReviewKey::Close => {
            close_overlay(&mut app.overlay);
        }
        ReviewKey::Choose(choice) => app.choose_sync_conflict(&choice),
    }
}
