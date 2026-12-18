//! The TUI through the binary, in a pseudoterminal, with a stub agent
//! (plan unit M5.10).
//!
//! The stub stands in for the agent frontend: it answers the frontend's
//! probes like the fixture Claude, and every real start appends its
//! arguments to a log, so a test sees when a session started and with what
//! prompt.

use std::io::{Read as _, Write as _};
#[path = "../support/compiled_fixture_core.rs"]
mod compiled_fixture;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use portable_pty::{Child, CommandBuilder, NativePtySystem, PtySize, PtySystem as _};

use super::support::{Mac, UNSET, WORKSPACE, World, edit_record, wait_until_or};

const ROWS: u16 = 40;
const COLS: u16 = 140;

/// The starts of a stub agent, one file each.
pub struct Stub {
    starts: PathBuf,
}

impl Stub {
    /// Makes the stub `mac`'s Claude command.
    pub fn install(mac: &Mac) -> Self {
        let starts = mac.home.join("agent-starts");
        std::fs::create_dir_all(&starts).expect("the start directory");
        let ver = mac.home.join("stub-ver.txt");
        let help = mac.home.join("stub-help.txt");
        let auth = mac.home.join("stub-auth.json");
        std::fs::write(
            mac.home.join(".claude.json"),
            r#"{"hasCompletedOnboarding":true,"projects":{}}"#,
        )
        .expect("seed claude profile");
        std::fs::write(&ver, "2.1.345 (Claude Code)\n").expect("stub ver");
        std::fs::write(
            &help,
            "--append-system-prompt --append-system-prompt-file --system-prompt-snapshot <on|off>\n",
        )
        .expect("stub help");
        std::fs::write(&auth, "{\"loggedIn\":true,\"authMethod\":\"api_key\"}\n")
            .expect("stub auth");
        let script = compiled_fixture::install_fixture(
            &mac.home,
            "stub-agent",
            &format!(
                "VERSION_FILE={}\nHELP_FILE={}\nAUTH_STATUS_FILE={}\nPID_DIR={}\nSLEEP_MS=300000\nDEFAULT_EXIT=0\n",
                ver.display(),
                help.display(),
                auth.display(),
                starts.display(),
            ),
        );
        edit_record(mac, |record| {
            record
                .env
                .insert("claude_cmd".to_owned(), script.display().to_string().into());
            record
                .env
                .insert("default_agent_frontend".to_owned(), "claude".into());
        });
        Self { starts }
    }

    /// The arguments of every start so far, in no particular order.
    pub fn starts(&self) -> Vec<String> {
        std::fs::read_dir(&self.starts)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .collect()
    }

    /// How many starts were seeded with `prompt`.
    pub fn started_with(&self, prompt: &str) -> usize {
        self.starts()
            .iter()
            .filter(|arguments| arguments.contains(prompt))
            .count()
    }
}

/// A running `brain` TUI.
pub struct Tui {
    child: Box<dyn Child + Send + Sync>,
    writer: Arc<Mutex<Box<dyn std::io::Write + Send>>>,
    screen: Arc<Mutex<vt100::Parser>>,
    /// When the process started, to tell its own log from older ones.
    opened: std::time::SystemTime,
    /// The `~/.cache/brain/logs` directory of this TUI's home.
    logs_dir: PathBuf,
}

impl Tui {
    /// Opens the TUI of `mac` on its workspace with extra `args`.
    pub fn open(world: &World, mac: &Mac, args: &[&str]) -> Self {
        Self::open_with(world, mac, &[], args)
    }

    /// [`Self::open`] with extra environment, which a runner the TUI
    /// starts inherits.
    pub fn open_with(world: &World, mac: &Mac, env: &[(&str, &str)], args: &[&str]) -> Self {
        let pair = NativePtySystem::default()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("a pseudoterminal");
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_brain"));
        command.args(["-w", WORKSPACE]);
        command.args(args);
        for name in UNSET {
            command.env_remove(name);
        }
        for (name, value) in world.environment(mac) {
            command.env(name, value);
        }
        command.env("TERM", "xterm-256color");
        for (name, value) in env {
            command.env(name, value);
        }
        command.cwd(&mac.home);
        let opened = std::time::SystemTime::now();
        let child = pair.slave.spawn_command(command).expect("the TUI");
        drop(pair.slave);
        let writer = Arc::new(Mutex::new(pair.master.take_writer().expect("a writer")));
        let screen = Arc::new(Mutex::new(vt100::Parser::new(ROWS, COLS, 0)));
        let mut reader = pair.master.try_clone_reader().expect("a reader");
        let (into, answer) = (Arc::clone(&screen), Arc::clone(&writer));
        std::thread::spawn(move || {
            let _master = pair.master;
            let mut buffer = [0_u8; 8192];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let chunk = &buffer[..read];
                answer_queries(chunk, &answer);
                into.lock().expect("the screen").process(chunk);
            }
        });
        Self {
            child,
            writer,
            screen,
            opened,
            logs_dir: mac.home.join(".cache/brain/logs"),
        }
    }

    /// Types `bytes` into the TUI.
    pub fn send(&self, bytes: &[u8]) {
        let mut writer = self.writer.lock().expect("the writer");
        writer.write_all(bytes).expect("typing into the TUI");
        writer.flush().expect("typing into the TUI");
    }

    /// The text on the screen now.
    pub fn screen(&self) -> String {
        self.screen.lock().expect("the screen").screen().contents()
    }

    /// The TUI process's own log, the `*__p<pid>*.log` file in its home
    /// logs directory written since it opened (`crate::logging`); empty
    /// until it exists.
    pub fn log(&self) -> String {
        let Some(pid) = self.child.process_id() else {
            return String::new();
        };
        let marker = format!("__p{pid}");
        std::fs::read_dir(&self.logs_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(&marker))
            .filter(|entry| {
                entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|modified| modified >= self.opened)
            })
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .collect()
    }

    /// Waits until the screen shows `text`.
    pub fn wait_for_text(&self, text: &str) {
        wait_until_or(
            &format!("the TUI shows {text:?}"),
            || self.screen().contains(text),
            || self.screen(),
        );
    }

    /// True once the process has exited.
    pub fn exited(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_some()
    }

    /// Quits with `Ctrl+Q` and waits until the process has exited.
    pub fn quit(mut self) {
        self.send(b"\x11");
        let screen = Arc::clone(&self.screen);
        wait_until_or(
            "the TUI exits",
            || self.exited(),
            || screen.lock().expect("the screen").screen().contents(),
        );
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        if !self.exited() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Answers the terminal queries a TUI library may wait on: the cursor
/// position and the primary device attributes.
fn answer_queries(chunk: &[u8], writer: &Mutex<Box<dyn std::io::Write + Send>>) {
    let contains = |needle: &[u8]| chunk.windows(needle.len()).any(|window| window == needle);
    let mut replies = Vec::new();
    if contains(b"\x1b[6n") {
        replies.extend_from_slice(b"\x1b[1;1R");
    }
    if contains(b"\x1b[c") {
        replies.extend_from_slice(b"\x1b[?62c");
    }
    if !replies.is_empty()
        && let Ok(mut writer) = writer.lock()
    {
        let _ = writer.write_all(&replies);
        let _ = writer.flush();
    }
}
