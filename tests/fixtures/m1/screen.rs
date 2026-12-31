//! Private vt100 terminal screen helper for M2 PTY acceptance frames.
//! Reads newline-delimited JSON commands on stdin and emits matching
//! sequence-checked JSON replies on stdout over private pipes.

use std::io::{self, BufRead, Write};

pub struct Screen {
    parser: vt100::Parser,
    rows: u16,
    cols: u16,
}

impl Screen {
    #[must_use]
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: vt100::Parser::new(rows, cols, 0),
            rows,
            cols,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.rows = rows;
        self.cols = cols;
        self.parser.screen_mut().set_size(rows, cols);
    }

    #[must_use]
    pub fn snapshot(&self) -> serde_json::Value {
        let screen = self.parser.screen();
        let (crow, ccol) = screen.cursor_position();
        let mut lines = Vec::with_capacity(usize::from(self.rows));
        for row in 0..self.rows {
            let mut line = String::new();
            for col in 0..self.cols {
                if let Some(cell) = screen.cell(row, col) {
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let contents = cell.contents();
                    if contents.is_empty() {
                        line.push(' ');
                    } else {
                        line.push_str(contents);
                    }
                } else {
                    line.push(' ');
                }
            }
            lines.push(line.trim_end().to_owned());
        }
        serde_json::json!({
            "rows": self.rows,
            "cols": self.cols,
            "cursor": [crow, ccol],
            "lines": lines,
        })
    }
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, String> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("odd hex length".to_owned());
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(format!("invalid hex byte: {byte}")),
    }
}

pub fn run_stdio() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    let mut screen = Screen::new(32, 120);

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        let seq = req["seq"].as_u64().unwrap_or(0);
        let op = req["op"].as_str().unwrap_or("");
        let reply = match op {
            "init" => {
                let rows = u16::try_from(req["rows"].as_u64().unwrap_or(32)).unwrap_or(32);
                let cols = u16::try_from(req["cols"].as_u64().unwrap_or(120)).unwrap_or(120);
                screen = Screen::new(rows, cols);
                serde_json::json!({ "ok": true, "seq": seq })
            }
            "feed" => {
                let hex = req["hex"].as_str().unwrap_or("");
                match decode_hex(hex) {
                    Ok(bytes) => {
                        screen.feed(&bytes);
                        serde_json::json!({ "ok": true, "seq": seq })
                    }
                    Err(err) => serde_json::json!({ "ok": false, "seq": seq, "error": err }),
                }
            }
            "resize" => {
                let rows = u16::try_from(req["rows"].as_u64().unwrap_or(32)).unwrap_or(32);
                let cols = u16::try_from(req["cols"].as_u64().unwrap_or(120)).unwrap_or(120);
                screen.resize(rows, cols);
                serde_json::json!({ "ok": true, "seq": seq })
            }
            "snapshot" => {
                let mut snap = screen.snapshot();
                snap["ok"] = serde_json::json!(true);
                snap["seq"] = serde_json::json!(seq);
                snap
            }
            "quit" => {
                writeln!(stdout, "{}", serde_json::json!({ "ok": true, "seq": seq }))?;
                stdout.flush()?;
                break;
            }
            other => serde_json::json!({
                "ok": false,
                "seq": seq,
                "error": format!("unknown op: {other}"),
            }),
        };
        writeln!(stdout, "{reply}")?;
        stdout.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erased_split_screen_and_overwritten_title_only_report_current_cells() {
        let mut screen = Screen::new(10, 40);
        screen.feed(b"\x1b[1;1HBrain | OldTitle");
        screen.feed(b"\x1b[2J\x1b[1;1HFullWidthTasks");
        let snap = screen.snapshot();
        let lines = snap["lines"].as_array().unwrap();
        assert_eq!(lines[0].as_str().unwrap(), "FullWidthTasks");
        assert!(
            !lines
                .iter()
                .any(|l| l.as_str().unwrap().contains("OldTitle"))
        );

        // Overwrite title in place via cursor move.
        screen.feed(b"\x1b[1;1HNewTitle      ");
        let snap2 = screen.snapshot();
        assert_eq!(snap2["lines"][0].as_str().unwrap(), "NewTitle");
    }

    #[test]
    fn split_utf8_across_chunks_and_successive_resizes_render_intact() {
        let mut screen = Screen::new(6, 30);
        // "Receiver · SMS" where '·' is [0xC2, 0xB7], split across two chunks.
        screen.feed(b"Receiver \xc2");
        screen.feed(b"\xb7 SMS");
        let snap = screen.snapshot();
        assert_eq!(snap["lines"][0].as_str().unwrap(), "Receiver · SMS");

        screen.resize(12, 80);
        let snap2 = screen.snapshot();
        assert_eq!(snap2["rows"].as_u64().unwrap(), 12);
        assert_eq!(snap2["cols"].as_u64().unwrap(), 80);
        assert_eq!(snap2["lines"][0].as_str().unwrap(), "Receiver · SMS");
    }
}
