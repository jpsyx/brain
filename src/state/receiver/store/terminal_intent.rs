//! Cross-kind terminal delivery guard shared by cancellation, completion, and
//! reconciliation inside `IMMEDIATE` transactions.

use anyhow::{Result, bail};

use crate::state::{ReceiverJobId, ReceiverJobToken};

/// Terminal intent state already recorded in `receiver_deliveries` for one job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::state::receiver) enum ExistingTerminalIntent {
    None,
    FinalAnswer,
    UnavailableNotice,
}

/// Inspect every terminal/control delivery row for `job_id`, rejecting corrupt
/// mixed terminal rows or mismatched `job_token` values.
pub(in crate::state::receiver) fn inspect_terminal_intents(
    tx: &rusqlite::Transaction<'_>,
    job_id: ReceiverJobId,
    expected_token: ReceiverJobToken,
) -> Result<ExistingTerminalIntent> {
    let mut statement = tx.prepare(
        "SELECT job_token, response_kind, envelope_json, state, delivery_id
         FROM receiver_deliveries
         WHERE job_id = ?1
           AND response_kind IN ('final-answer','unavailable-notice',
                                 'control-acknowledgement','fallback-notice')",
    )?;
    let rows = statement.query_map([job_id.to_string()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;

    let expected_token_str = expected_token.to_string();
    let mut has_final_answer = false;
    let mut has_unavailable = false;

    for row in rows {
        let (job_token, kind, _envelope, _state, _delivery_id) = row?;
        if job_token != expected_token_str {
            bail!("corrupt receiver_deliveries row: job_token mismatch for job {job_id}");
        }
        match kind.as_str() {
            "final-answer" => has_final_answer = true,
            "unavailable-notice" => has_unavailable = true,
            "control-acknowledgement" | "fallback-notice" => {}
            other => bail!("unexpected receiver delivery response_kind: {other}"),
        }
    }

    if has_final_answer && has_unavailable {
        bail!("corrupt receiver_deliveries: both final-answer and unavailable-notice exist for job {job_id}");
    }
    if has_final_answer {
        Ok(ExistingTerminalIntent::FinalAnswer)
    } else if has_unavailable {
        Ok(ExistingTerminalIntent::UnavailableNotice)
    } else {
        Ok(ExistingTerminalIntent::None)
    }
}
