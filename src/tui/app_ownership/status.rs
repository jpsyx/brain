//! Receiver status reads shared by the palette and its local fixtures.

use std::sync::mpsc::{Receiver, TryRecvError};

pub(in crate::tui) type Read = Box<dyn FnOnce() -> anyhow::Result<(bool, String)> + Send>;

#[derive(Default)]
pub(super) struct Status {
    worker: Option<Receiver<anyhow::Result<(bool, String)>>>,
    next: Option<Read>,
    wanted: bool,
}

impl Status {
    pub(super) fn start(&mut self, read: Read) {
        self.wanted = true;
        if self.worker.is_some() {
            self.next = Some(read);
        } else {
            self.worker = Some(super::in_background("brain-receiver-status", read));
        }
    }

    pub(super) fn cancel(&mut self) {
        self.wanted = false;
        self.next = None;
    }

    pub(super) fn poll(&mut self) -> Option<anyhow::Result<(bool, String)>> {
        let result = match self.worker.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!(
                "Brain could not read receiver status. Try again."
            )),
            Ok(result) => result,
        };
        self.worker = None;
        if let Some(read) = self.next.take() {
            self.start(read);
            return None;
        }
        std::mem::take(&mut self.wanted).then_some(result)
    }

    #[cfg(test)]
    pub(super) const fn pending(&self) -> bool {
        self.worker.is_some()
    }
}

pub(super) fn reader(context: crate::workspace::CommandContext) -> Read {
    Box::new(move || {
        let status = crate::command::server::read_receiver_status(&context)?;
        let work = crate::command::server::read_work_state(&context);
        Ok((
            status.enabled,
            crate::command::server::receiver_status_flash(
                status,
                &work,
                crate::theme::Theme::dark(false),
            ),
        ))
    })
}
