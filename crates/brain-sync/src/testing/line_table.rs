//! A trivial table adapter for engine tests (plan unit M3.2).
//!
//! It claims one path. Its file has one cell per line:
//! `row<TAB>field<TAB>value`, and `row<TAB><TAB>` for the row itself. Any
//! other line, and a field whose row has no line, makes the file invalid.
//! Writing keeps the order of existing lines and appends new ones.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use crate::model::{RelPath, Target, Value};
use crate::table::{
    Cells, TableAdapter, TableError, TableHistory, remove_if_unchanged, replace_if_unchanged,
};

/// One claimed table file of tab-separated lines.
#[derive(Debug)]
pub struct LineTable {
    path: RelPath,
    required: bool,
    uppercase: Option<String>,
    fill: Option<String>,
    lock: Mutex<()>,
}

impl LineTable {
    #[must_use]
    pub const fn new(path: RelPath) -> Self {
        Self {
            path,
            required: false,
            uppercase: None,
            fill: None,
            lock: Mutex::new(()),
        }
    }

    /// An absent file is invalid, never empty.
    #[must_use]
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Writing uppercases this field's values, standing in for a domain
    /// rule.
    #[must_use]
    pub fn uppercase(mut self, field: &str) -> Self {
        self.uppercase = Some(field.to_owned());
        self
    }

    /// Writing gives every row this field, empty where `decide` left it
    /// out, standing in for a table with fixed columns.
    #[must_use]
    pub fn fill(mut self, field: &str) -> Self {
        self.fill = Some(field.to_owned());
        self
    }
}

/// One line: the row, the field (empty for the row's own line) and the
/// value.
type Line = (String, String, String);

impl LineTable {
    fn target(&self, row: &str, field: &str) -> Target {
        if field.is_empty() {
            Target::Row {
                table: self.path.clone(),
                row: row.to_owned(),
            }
        } else {
            Target::Field {
                table: self.path.clone(),
                row: row.to_owned(),
                field: field.to_owned(),
            }
        }
    }

    fn cells(&self, lines: &[Line]) -> Cells {
        lines
            .iter()
            .map(|(row, field, value)| {
                let value = if field.is_empty() {
                    Value::Present
                } else {
                    Value::Text(value.clone())
                };
                (self.target(row, field), value)
            })
            .collect()
    }

    /// The file's text and lines, or `None` when it is absent.
    fn load(&self, root: &Path) -> Result<Option<(String, Vec<Line>)>, TableError> {
        let text = match fs::read_to_string(self.path.under(root)) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(TableError::Io(error)),
        };
        let lines = Self::parse(&text)?;
        Ok(Some((text, lines)))
    }

    fn parse(text: &str) -> Result<Vec<Line>, TableError> {
        let mut out: Vec<Line> = Vec::new();
        for line in text.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            let [row, field, value] = parts[..] else {
                return Err(TableError::Invalid(format!("not three cells: {line:?}")));
            };
            if row.is_empty() || (field.is_empty() && !value.is_empty()) {
                return Err(TableError::Invalid(format!("a bad line: {line:?}")));
            }
            if out.iter().any(|(r, f, _)| r == row && f == field) {
                return Err(TableError::Invalid(format!("a repeated cell: {line:?}")));
            }
            out.push((row.to_owned(), field.to_owned(), value.to_owned()));
        }
        let rowless = out.iter().find(|(row, field, _)| {
            !field.is_empty() && !out.iter().any(|(r, f, _)| r == row && f.is_empty())
        });
        if let Some((row, field, _)) = rowless {
            return Err(TableError::Invalid(format!(
                "a cell of row {row:?} has no row line: {field:?}"
            )));
        }
        Ok(out)
    }

    /// The line `wanted` has for `(row, field)`, if it has one.
    fn wanted_line(&self, wanted: &Cells, row: &str, field: &str) -> Option<Line> {
        match wanted.get(&self.target(row, field))? {
            Value::Present if field.is_empty() => {
                Some((row.to_owned(), String::new(), String::new()))
            }
            Value::Text(text) if !field.is_empty() => {
                let text = if self.uppercase.as_deref() == Some(field) {
                    text.to_uppercase()
                } else {
                    text.clone()
                };
                Some((row.to_owned(), field.to_owned(), text))
            }
            _ => None,
        }
    }

    /// Writes `lines` through a sibling temporary file swapped in, or
    /// removes the file when there are none, only while the file holds
    /// `read` (`None`: absent).
    fn store(&self, root: &Path, read: Option<&str>, lines: &[Line]) -> Result<(), TableError> {
        let full = self.path.under(root);
        if lines.is_empty() {
            return read.map_or(Ok(()), |read| remove_if_unchanged(&full, read.as_bytes()));
        }
        let mut body = String::new();
        for (row, field, value) in lines {
            for part in [row.as_str(), "\t", field, "\t", value, "\n"] {
                body.push_str(part);
            }
        }
        replace_if_unchanged(&full, read.map(str::as_bytes), body.as_bytes())
    }
}

impl TableAdapter for LineTable {
    fn claims(&self, path: &RelPath) -> bool {
        *path == self.path
    }

    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError> {
        debug_assert_eq!(*path, self.path);
        match self.load(root)? {
            Some((_, lines)) => Ok(Some(self.cells(&lines))),
            None if self.required => Err(TableError::Invalid("the table is missing".to_owned())),
            None => Ok(None),
        }
    }

    fn write(
        &self,
        root: &Path,
        path: &RelPath,
        _history: &dyn TableHistory,
        decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>,
    ) -> Result<Cells, TableError> {
        debug_assert_eq!(*path, self.path);
        let _guard = self.lock.lock().map_err(|_| TableError::Busy)?;
        let (read, lines) = match self.load(root)? {
            Some((text, lines)) => (Some(text), lines),
            None => (None, Vec::new()),
        };
        let current = self.cells(&lines);
        let wanted = decide(&current)?;
        if wanted == current {
            return Ok(current);
        }
        let mut out: Vec<Line> = lines
            .iter()
            .filter_map(|(row, field, _)| self.wanted_line(&wanted, row, field))
            .collect();
        let mut added: Vec<Line> = wanted
            .keys()
            .filter_map(|target| match target {
                Target::Row { row, .. } => self.wanted_line(&wanted, row, ""),
                Target::Field { row, field, .. } => self.wanted_line(&wanted, row, field),
                Target::File(_) | Target::Meta { .. } => None,
            })
            .filter(|(row, field, _)| !out.iter().any(|(r, f, _)| r == row && f == field))
            .collect();
        if let Some(fill) = &self.fill {
            let mut fills = Vec::new();
            for (row, field, _) in out.iter().chain(&added) {
                let filled = out
                    .iter()
                    .chain(&added)
                    .any(|(r, f, _)| r == row && f == fill);
                if field.is_empty() && !filled {
                    fills.push((row.clone(), fill.clone(), String::new()));
                }
            }
            added.append(&mut fills);
        }
        added.sort();
        out.extend(added);
        self.store(root, read.as_deref(), &out)?;
        Ok(self.cells(&out))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;

    struct NoHistory;

    impl TableHistory for NoHistory {
        fn texts(&self, _field: &str) -> Vec<String> {
            Vec::new()
        }
    }

    fn rel() -> RelPath {
        RelPath::new("data/t.txt").unwrap()
    }

    fn row(name: &str) -> Target {
        Target::Row {
            table: rel(),
            row: name.to_owned(),
        }
    }

    fn field(row: &str, name: &str, value: &str) -> (Target, Value) {
        (
            Target::Field {
                table: rel(),
                row: row.to_owned(),
                field: name.to_owned(),
            },
            Value::Text(value.to_owned()),
        )
    }

    fn write_with(table: &LineTable, root: &Path, wanted: &Cells) -> Cells {
        table
            .write(root, &rel(), &NoHistory, &mut |_| Ok(wanted.clone()))
            .unwrap()
    }

    #[test]
    fn it_claims_its_path_and_reads_cells() {
        let dir = tempfile::tempdir().unwrap();
        let table = LineTable::new(rel());
        assert!(table.claims(&rel()));
        assert!(!table.claims(&RelPath::new("data/other.txt").unwrap()));
        assert_eq!(table.read(dir.path(), &rel()).unwrap(), None);
        fs::create_dir_all(dir.path().join("data")).unwrap();
        fs::write(dir.path().join("data/t.txt"), "r1\t\t\nr1\tname\tA b\n").unwrap();
        let cells: Cells = [(row("r1"), Value::Present), field("r1", "name", "A b")]
            .into_iter()
            .collect();
        assert_eq!(table.read(dir.path(), &rel()).unwrap(), Some(cells));
    }

    #[test]
    fn a_bad_line_or_a_missing_required_file_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let required = LineTable::new(rel()).required();
        assert!(matches!(
            required.read(dir.path(), &rel()),
            Err(TableError::Invalid(_))
        ));
        fs::create_dir_all(dir.path().join("data")).unwrap();
        for bad in [
            "r1\n",
            "r1\ta\tb\tc\n",
            "\tname\tv\n",
            "r1\t\tv\n",
            "r1\tname\tv\n",
        ] {
            fs::write(dir.path().join("data/t.txt"), bad).unwrap();
            assert!(
                matches!(
                    LineTable::new(rel()).read(dir.path(), &rel()),
                    Err(TableError::Invalid(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn writing_keeps_line_order_appends_and_applies_the_rule() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data/t.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "r2\t\t\nr2\tcode\tz\nr1\t\t\nr1\tcode\tq\n").unwrap();
        let table = LineTable::new(rel()).uppercase("code");
        let wanted: Cells = [
            (row("r1"), Value::Present),
            field("r1", "code", "new"),
            (row("r3"), Value::Present),
            field("r3", "name", "n"),
            (row("r2"), Value::Present),
        ]
        .into_iter()
        .collect();
        let written = write_with(&table, dir.path(), &wanted);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "r2\t\t\nr1\t\t\nr1\tcode\tNEW\nr3\t\t\nr3\tname\tn\n"
        );
        assert_eq!(
            written.get(&field("r1", "code", "").0),
            Some(&Value::Text("NEW".into()))
        );
        assert_eq!(table.read(dir.path(), &rel()).unwrap(), Some(written));
    }

    #[test]
    fn an_identity_write_never_touches_the_file_and_an_empty_one_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data/t.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "r1\t\t\n").unwrap();
        let table = LineTable::new(rel());
        let inode = fs::metadata(&file).unwrap().ino();
        let current = table.read(dir.path(), &rel()).unwrap().unwrap();
        assert_eq!(write_with(&table, dir.path(), &current), current);
        assert_eq!(fs::metadata(&file).unwrap().ino(), inode);
        assert!(write_with(&table, dir.path(), &Cells::new()).is_empty());
        assert!(!file.exists());
    }
}
