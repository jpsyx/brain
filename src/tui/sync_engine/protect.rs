//! "Protect file from sync" and "Stop protecting file" (plan unit M5.8),
//! and the protection an editor tab registers for the file it opens.

use std::path::Path;

use crate::open_target::EditProtection;
use crate::tui::App;
use crate::tui::modal_state::FlashKind;

impl App {
    /// What an editor tab opened from this shell needs to protect its file
    /// while it is open: only on a v2 workspace, and only when this
    /// process knows its own binary.
    #[must_use]
    pub(crate) fn edit_protection(&self) -> Option<EditProtection> {
        if !self.services.sync_engine_bound() {
            return None;
        }
        let brain = std::env::current_exe().ok()?;
        Some(EditProtection {
            brain,
            workspace: self.context.workspace().name().as_str().to_owned(),
        })
    }

    /// Protects the file at `path` from sync replacement (`protect`), or
    /// ends its manual protection. Never waits for the runner.
    pub(crate) fn protect_entry(&mut self, path: &Path, protect: bool) {
        let workspace = self.context.workspace();
        if !self.services.sync_engine_bound() {
            self.status.set_flash(FlashKind::Info(format!(
                "{} syncs with the legacy engine; protecting a file needs the new sync engine (protocol 2)",
                workspace.name().as_str()
            )));
            return;
        }
        let relative =
            match crate::sync::v2::lease::relative(workspace.root(), &path.display().to_string()) {
                Ok(relative) => relative,
                Err(error) => {
                    self.status
                        .set_flash(FlashKind::Error(format!("⚠ {error:#}")));
                    return;
                }
            };
        let flash = if protect {
            self.services
                .protect_from_sync(workspace, &relative)
                .map(|()| FlashKind::Info(format!("✓ protected {relative} from sync")))
        } else {
            self.services
                .unprotect_from_sync(workspace, &relative)
                .map(|removed| {
                    FlashKind::Info(if removed > 0 {
                        format!("✓ stopped protecting {relative}")
                    } else {
                        format!("{relative} was not protected")
                    })
                })
        };
        let flash = flash.unwrap_or_else(|error| {
            crate::logging::log(format!("sync v2: protect={protect} {relative}: {error:#}"));
            FlashKind::Error(format!(
                "⚠ could not change the protection of {relative}: {error}"
            ))
        });
        self.status.set_flash(flash);
    }
}
