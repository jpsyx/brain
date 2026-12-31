//! Reads that never write, shared by decisions and status.

use rusqlite::{Connection, OptionalExtension as _, Row};

use crate::agent::AgentKind;
use crate::ownership::model::{
    AgentProcess, LaunchRow, LaunchState, NativeConversation, Owner, SessionRole, TuiId, TuiRow,
};
use crate::ownership::schema::{Record, RecordError};

/// Everything in the record.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Contents {
    pub tuis: Vec<TuiRow>,
    pub owners: Vec<Owner>,
}

const OWNER: &str = "
SELECT launches.launch_nonce, launches.tui_id, launches.workspace_id, launches.instance_id,
       launches.tab_title, launches.role, launches.frontend, launches.native_id, launches.state,
       launches.agent_pid, launches.agent_started, launches.revision,
       tuis.workspace_id, tuis.workspace_name, tuis.brain_version, tuis.pid,
       tuis.process_started, tuis.live_lock, tuis.started_at,
       EXISTS (SELECT 1 FROM tuis AS newer WHERE newer.pid = tuis.pid
               AND newer.process_started = tuis.process_started AND newer.rowid > tuis.rowid)
FROM launches JOIN tuis ON tuis.tui_id = launches.tui_id";

const TUI: &str = "
SELECT tuis.tui_id, tuis.workspace_id, tuis.workspace_name, tuis.brain_version, tuis.pid,
       tuis.process_started, tuis.live_lock, tuis.started_at,
       EXISTS (SELECT 1 FROM tuis AS newer WHERE newer.pid = tuis.pid
               AND newer.process_started = tuis.process_started AND newer.rowid > tuis.rowid)
FROM tuis ORDER BY tuis.rowid";

impl Record {
    /// The launch that holds `conversation`.
    pub fn owner_of(
        &self,
        conversation: &NativeConversation,
    ) -> Result<Option<Owner>, RecordError> {
        self.read_checked(|conn| {
            let sql = format!(
                "{OWNER} JOIN claims ON claims.launch_nonce = launches.launch_nonce
                 WHERE claims.frontend = ?1 AND claims.native_id = ?2"
            );
            Ok(conn
                .query_row(
                    &sql,
                    (conversation.frontend.as_str(), &conversation.native_id),
                    owner,
                )
                .optional()?)
        })
    }

    /// The launch `nonce`.
    pub fn launch(&self, nonce: &str) -> Result<Option<Owner>, RecordError> {
        self.read_checked(|conn| launch(conn, nonce))
    }

    /// Whether anything unfinished is recorded for this tab or receiver run.
    pub fn instance_owners(&self, instance: &str) -> Result<Vec<Owner>, RecordError> {
        self.read_checked(|conn| {
            owners(
                conn,
                &format!("{OWNER} WHERE launches.instance_id = ?1"),
                [instance],
            )
        })
    }

    /// A downgrade must also see damage that an inner join would hide.
    pub(crate) fn validated_contents(&self) -> Result<Contents, RecordError> {
        self.contents()
    }

    /// Every TUI, and every launch with its TUI, in start order.
    pub fn contents(&self) -> Result<Contents, RecordError> {
        self.read_checked(contents)
    }
}

pub(super) fn validate_integrity(conn: &Connection) -> Result<(), RecordError> {
    super::claims::validate_contents(conn)?;
    // Damaged tables may have lost the declarations checked by SQLite.
    let orphaned: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pragma_foreign_key_check)
             OR EXISTS (SELECT 1 FROM launches WHERE NOT EXISTS
                        (SELECT 1 FROM tuis WHERE tuis.tui_id = launches.tui_id))
             OR EXISTS (SELECT 1 FROM claims WHERE NOT EXISTS
                        (SELECT 1 FROM launches WHERE launches.launch_nonce = claims.launch_nonce))",
        [],
        |row| row.get(0),
    )?;
    if orphaned {
        return Err(RecordError::Damaged("orphaned ownership row".to_owned()));
    }
    // Without its claim, a recorded conversation would look free to the next launch.
    let unclaimed: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM launches WHERE native_id IS NOT NULL AND NOT EXISTS
                        (SELECT 1 FROM claims WHERE claims.frontend = launches.frontend
                         AND claims.native_id = launches.native_id
                         AND claims.launch_nonce = launches.launch_nonce))",
        [],
        |row| row.get(0),
    )?;
    if unclaimed {
        return Err(RecordError::Damaged(
            "launch conversation without its claim".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn contents(conn: &Connection) -> Result<Contents, RecordError> {
    let tuis = {
        let mut statement = conn.prepare(TUI)?;
        let rows = statement.query_map([], |row| tui(row, text_id(row, 0)?, 1))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let owners = owners(conn, &format!("{OWNER} ORDER BY launches.rowid"), [])?;
    Ok(Contents { tuis, owners })
}

pub(super) fn launch(conn: &Connection, nonce: &str) -> Result<Option<Owner>, RecordError> {
    let sql = format!("{OWNER} WHERE launches.launch_nonce = ?1");
    Ok(conn.query_row(&sql, [nonce], owner).optional()?)
}

fn owners(
    conn: &Connection,
    sql: &str,
    parameters: impl rusqlite::Params,
) -> Result<Vec<Owner>, RecordError> {
    let mut statement = conn.prepare(sql)?;
    let rows = statement.query_map(parameters, owner)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn owner(row: &Row<'_>) -> rusqlite::Result<Owner> {
    let tui_id = text_id(row, 1)?;
    let pid: Option<u32> = row.get(9)?;
    let started: Option<String> = row.get(10)?;
    Ok(Owner {
        launch: LaunchRow {
            launch_nonce: row.get(0)?,
            tui_id,
            workspace_id: row.get(2)?,
            instance_id: row.get(3)?,
            tab_title: row.get(4)?,
            role: parsed(row, 5, SessionRole::parse)?,
            frontend: parsed(row, 6, AgentKind::parse_exact)?,
            native_id: row.get(7)?,
            state: parsed(row, 8, LaunchState::parse)?,
            agent: pid.map(|pid| AgentProcess { pid, started }),
            revision: row.get(11)?,
        },
        tui: tui(row, tui_id, 12)?,
    })
}

/// A TUI whose columns after `tui_id` start at `first`.
fn tui(row: &Row<'_>, tui_id: TuiId, first: usize) -> rusqlite::Result<TuiRow> {
    Ok(TuiRow {
        tui_id,
        workspace_id: row.get(first)?,
        workspace_name: row.get(first + 1)?,
        brain_version: row.get(first + 2)?,
        process: AgentProcess {
            pid: row.get(first + 3)?,
            started: row.get(first + 4)?,
        },
        live_lock: row.get(first + 5)?,
        started_at: row.get(first + 6)?,
        superseded: row.get(first + 7)?,
    })
}

fn text_id(row: &Row<'_>, column: usize) -> rusqlite::Result<TuiId> {
    parsed(row, column, TuiId::parse)
}

fn parsed<T>(
    row: &Row<'_>,
    column: usize,
    parse: impl FnOnce(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    let text: String = row.get(column)?;
    parse(&text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            "unknown ownership value".into(),
        )
    })
}
