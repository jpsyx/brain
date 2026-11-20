//! The simulated user's edits: saving or deleting a file, and editing the
//! table by hand. An edit whose subject is missing (deleting an absent file,
//! setting a cell of an absent row) does nothing.

use sha2::{Digest as _, Sha256};

use super::ops::Op;
use super::workspace::{self, FIELDS, FILES, Line, ROWS, TOKENS, VALUES};
use super::world::{World, table_path};
use crate::clock::Clock;
use crate::model::{Digest, RelPath, Target, Value};

fn row(name: &str) -> Target {
    Target::Row {
        table: table_path(),
        row: name.to_owned(),
    }
}

fn field(row: &str, name: &str) -> Target {
    Target::Field {
        table: table_path(),
        row: row.to_owned(),
        field: name.to_owned(),
    }
}

fn blob(content: &[u8]) -> Value {
    Value::Blob {
        sha256: Digest(Sha256::digest(content).into()),
        len: content.len() as u64,
    }
}

impl World {
    /// A user edit: saves or deletes a file or edits the table, logs what it
    /// saved, and hints the path, as the watcher would.
    pub(super) fn edit(&mut self, op_index: usize, op: &Op) -> anyhow::Result<String> {
        let (replica, path) = match op {
            Op::Write { replica, path, .. } | Op::Delete { replica, path } => {
                (*replica, FILES[*path])
            }
            Op::SetCell { replica, .. }
            | Op::AddRow { replica, .. }
            | Op::DeleteRow { replica, .. } => (*replica, workspace::TABLE),
            _ => unreachable!("not an edit"),
        };
        let ms = self.nodes[replica].clock.now_ms();
        let nanos = 1 + u32::try_from(op_index % 999_998).expect("below a million");
        let root = self.nodes[replica].root().to_path_buf();
        let note = match op {
            Op::Write {
                path,
                token,
                repeat,
                rename,
                ..
            } => {
                let content = TOKENS[*token].repeat(*repeat);
                workspace::write(
                    &root,
                    path_name(*path),
                    content.as_bytes(),
                    ms,
                    nanos,
                    *rename,
                )?;
                self.edits.save(
                    op_index,
                    replica,
                    file_target(path_name(*path)),
                    blob(content.as_bytes()),
                );
                String::new()
            }
            Op::Delete { path, .. } => {
                self.edits.replace(replica, &file_target(path_name(*path)));
                if workspace::remove(&root, path_name(*path))? {
                    String::new()
                } else {
                    " (absent)".to_owned()
                }
            }
            table_op => {
                let mut lines = workspace::read_table(&root)?;
                if !self.table_edit(op_index, replica, table_op, &mut lines) {
                    return Ok(" (no such row)".to_owned());
                }
                workspace::write_table(&root, &lines, ms, nanos)?;
                String::new()
            }
        };
        let rel = RelPath::new(path).expect("a valid path");
        self.nodes[replica].engine().hint(&[rel])?;
        Ok(note)
    }

    /// Applies a table edit to `lines` and logs it. False when its row is
    /// missing (or, to add, already there).
    fn table_edit(
        &mut self,
        op_index: usize,
        replica: usize,
        op: &Op,
        lines: &mut Vec<Line>,
    ) -> bool {
        let has_row =
            |lines: &[Line], name: &str| lines.iter().any(|(r, f, _)| r == name && f.is_empty());
        match op {
            Op::SetCell {
                row: r,
                field: f,
                value: v,
                ..
            } => {
                let (name, fname, value) = (ROWS[*r], FIELDS[*f], VALUES[*v]);
                if !has_row(lines, name) {
                    return false;
                }
                match lines.iter_mut().find(|(r, f, _)| r == name && f == fname) {
                    Some(line) => value.clone_into(&mut line.2),
                    None => lines.push((name.to_owned(), fname.to_owned(), value.to_owned())),
                }
                self.edits.save(
                    op_index,
                    replica,
                    field(name, fname),
                    Value::Text(value.to_owned()),
                );
            }
            Op::AddRow {
                row: r, value: v, ..
            } => {
                let (name, value) = (ROWS[*r], VALUES[*v]);
                if has_row(lines, name) {
                    return false;
                }
                lines.push((name.to_owned(), String::new(), String::new()));
                lines.push((name.to_owned(), FIELDS[0].to_owned(), value.to_owned()));
                self.edits
                    .save(op_index, replica, row(name), Value::Present);
                self.edits.save(
                    op_index,
                    replica,
                    field(name, FIELDS[0]),
                    Value::Text(value.to_owned()),
                );
            }
            Op::DeleteRow { row: r, .. } => {
                let name = ROWS[*r];
                if !has_row(lines, name) {
                    return false;
                }
                lines.retain(|(r, _, _)| r != name);
                self.edits.replace(replica, &row(name));
                for fname in FIELDS {
                    self.edits.replace(replica, &field(name, fname));
                }
            }
            _ => unreachable!("not a table edit"),
        }
        true
    }
}

const fn path_name(path: usize) -> &'static str {
    FILES[path]
}

fn file_target(path: &str) -> Target {
    Target::File(RelPath::new(path).expect("a valid path"))
}
