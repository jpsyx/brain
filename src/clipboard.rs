//! Environment-aware clipboard: native tools locally, OSC 52 over SSH
//! and tmux, with honest reporting when no transport can work.

use std::io::{self, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, anyhow, bail};
use base64::Engine as _;

/// Largest raw payload OSC 52 can carry (about 98.7 KiB once base64
/// encoded). Log paths always fit; large excerpts may not.
pub const MAX_OSC52_RAW_BYTES: usize = 74_000;

/// The transport one copy will use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardBackend {
    Pbcopy,
    WlCopy,
    Xclip,
    Xsel,
    Osc52Direct,
    Osc52TmuxPassthrough,
    Osc52TmuxClipboard,
    Osc52TmuxPassthroughUnverified,
}

impl ClipboardBackend {
    /// Short human name for status lines.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pbcopy => "pbcopy",
            Self::WlCopy => "wl-copy",
            Self::Xclip => "xclip",
            Self::Xsel => "xsel",
            Self::Osc52Direct => "OSC 52",
            Self::Osc52TmuxPassthrough | Self::Osc52TmuxPassthroughUnverified => {
                "OSC 52 (tmux passthrough)"
            }
            Self::Osc52TmuxClipboard => "OSC 52 (tmux clipboard)",
        }
    }

}

/// What a successful copy used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardReport {
    pub backend: ClipboardBackend,
    pub detail: String,
}

/// The environment facts backend selection reads. Pure so the matrix is
/// testable without a terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardEnv {
    pub ssh_connection: Option<String>,
    pub ssh_tty: Option<String>,
    pub tmux: Option<String>,
    pub term: Option<String>,
    pub wayland_display: Option<String>,
    pub display: Option<String>,
    pub os: String,
}

impl ClipboardEnv {
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            ssh_connection: std::env::var("SSH_CONNECTION").ok(),
            ssh_tty: std::env::var("SSH_TTY").ok(),
            tmux: std::env::var("TMUX").ok(),
            term: std::env::var("TERM").ok(),
            wayland_display: std::env::var("WAYLAND_DISPLAY").ok(),
            display: std::env::var("DISPLAY").ok(),
            os: std::env::consts::OS.to_owned(),
        }
    }
}

/// Tmux clipboard options as probed from `tmux show-options`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TmuxClipboardCaps {
    pub allow_passthrough: Option<String>,
    pub set_clipboard: Option<String>,
}

fn non_empty(value: Option<&String>) -> bool {
    value.is_some_and(|text| !text.trim().is_empty())
}

fn normalized(value: Option<&String>) -> Option<String> {
    value
        .map(|text| text.trim().to_ascii_lowercase())
        .filter(|text| !text.is_empty())
}

/// Pick the clipboard backend for `env`, or explain why none can work.
///
/// # Errors
///
/// Returns a human reason when `TERM=dumb` rules out OSC 52 over SSH/tmux,
/// or when tmux has both clipboard options explicitly off.
pub fn select_clipboard_backend(
    env: &ClipboardEnv,
    caps: Option<&TmuxClipboardCaps>,
) -> Result<ClipboardBackend, String> {
    let is_ssh =
        non_empty(env.ssh_connection.as_ref()) || non_empty(env.ssh_tty.as_ref());
    let in_tmux = non_empty(env.tmux.as_ref());
    if is_ssh || in_tmux {
        if env.term.as_deref() == Some("dumb") {
            return Err("TERM=dumb does not support OSC 52 clipboard".to_owned());
        }
        if in_tmux {
            let allow =
                caps.and_then(|caps| normalized(caps.allow_passthrough.as_ref()));
            let set = caps.and_then(|caps| normalized(caps.set_clipboard.as_ref()));
            if matches!(allow.as_deref(), Some("on" | "all")) {
                return Ok(ClipboardBackend::Osc52TmuxPassthrough);
            }
            if matches!(set.as_deref(), Some("on" | "external")) {
                return Ok(ClipboardBackend::Osc52TmuxClipboard);
            }
            if allow.as_deref() == Some("off") && set.as_deref() == Some("off") {
                return Err(
                    "tmux clipboard is disabled (allow-passthrough=off, set-clipboard=off); \
                     enable one in tmux.conf"
                        .to_owned(),
                );
            }
            return Ok(ClipboardBackend::Osc52TmuxPassthroughUnverified);
        }
        return Ok(ClipboardBackend::Osc52Direct);
    }
    if env.os == "macos" {
        return Ok(ClipboardBackend::Pbcopy);
    }
    if non_empty(env.wayland_display.as_ref()) {
        return Ok(ClipboardBackend::WlCopy);
    }
    if non_empty(env.display.as_ref()) {
        return Ok(ClipboardBackend::Xclip);
    }
    Ok(ClipboardBackend::Osc52Direct)
}

/// OSC 52 direct sequence for `bytes`.
#[must_use]
pub fn encode_osc52_direct(bytes: &[u8]) -> Vec<u8> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("\x1b]52;c;{encoded}\x07").into_bytes()
}

/// OSC 52 wrapped in a tmux DCS passthrough sequence.
#[must_use]
pub fn encode_osc52_tmux_passthrough(bytes: &[u8]) -> Vec<u8> {
    let mut wrapped = b"\x1bPtmux;\x1b".to_vec();
    wrapped.extend_from_slice(&encode_osc52_direct(bytes));
    wrapped.extend_from_slice(b"\x1b\\");
    wrapped
}

/// Copy a path using the ambient environment.
pub fn copy_path(path: &Path) -> Result<ClipboardReport> {
    copy_bytes(path.as_os_str().as_encoded_bytes())
}

/// Copy text using the ambient environment.
pub fn copy_text(text: &str) -> Result<ClipboardReport> {
    copy_bytes(text.as_bytes())
}

/// Copy text with an explicit environment (the testable seam behind
/// [`copy_text`]).
pub fn copy_text_in(
    env: &ClipboardEnv,
    caps: Option<&TmuxClipboardCaps>,
    text: &str,
) -> Result<ClipboardReport> {
    copy_bytes_in(env, caps, text.as_bytes())
}

fn copy_bytes(bytes: &[u8]) -> Result<ClipboardReport> {
    let env = ClipboardEnv::from_env();
    let caps = if non_empty(env.tmux.as_ref()) {
        probe_tmux_caps()
    } else {
        None
    };
    copy_bytes_in(&env, caps.as_ref(), bytes)
}

fn copy_bytes_in(
    env: &ClipboardEnv,
    caps: Option<&TmuxClipboardCaps>,
    bytes: &[u8],
) -> Result<ClipboardReport> {
    let backend = select_clipboard_backend(env, caps).map_err(|reason| anyhow!(reason))?;
    let used = match backend {
        ClipboardBackend::Pbcopy => {
            run_clipboard_command("pbcopy", &[], bytes)?;
            backend
        }
        ClipboardBackend::WlCopy | ClipboardBackend::Xclip | ClipboardBackend::Xsel => {
            copy_with_linux_fallbacks(backend, bytes)?
        }
        ClipboardBackend::Osc52Direct
        | ClipboardBackend::Osc52TmuxPassthrough
        | ClipboardBackend::Osc52TmuxClipboard
        | ClipboardBackend::Osc52TmuxPassthroughUnverified => {
            check_osc52_size(bytes)?;
            write_osc52(backend, bytes)?;
            backend
        }
    };
    let detail = if used == ClipboardBackend::Osc52TmuxPassthroughUnverified {
        "OSC 52 (tmux passthrough attempted; tmux options could not be verified)".to_owned()
    } else {
        used.label().to_owned()
    };
    Ok(ClipboardReport {
        backend: used,
        detail,
    })
}

fn check_osc52_size(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_OSC52_RAW_BYTES {
        bail!(
            "Clipboard payload is {} bytes, over the 74,000-byte OSC 52 limit; \
             copy the log path instead or open the log as a text file",
            bytes.len()
        );
    }
    Ok(())
}

fn write_osc52(backend: ClipboardBackend, bytes: &[u8]) -> Result<()> {
    let sequence = match backend {
        ClipboardBackend::Osc52TmuxPassthrough
        | ClipboardBackend::Osc52TmuxPassthroughUnverified => {
            encode_osc52_tmux_passthrough(bytes)
        }
        _ => encode_osc52_direct(bytes),
    };
    let mut tty = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/tty")
        .map_err(|_| anyhow!("No controlling terminal (/dev/tty) available for OSC 52 clipboard"))?;
    tty.write_all(&sequence)?;
    tty.flush()?;
    Ok(())
}

/// Returns `Ok(false)` when the program is not installed, so Linux
/// selection can fall through to the next tool. A program that runs and
/// exits non-zero is an error with its exact stderr preserved.
fn try_clipboard_command(program: &str, args: &[&str], bytes: &[u8]) -> Result<bool> {
    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let write_result = child.stdin.take().map_or_else(
        || Err(io::Error::other(format!("{program} stdin was unavailable"))),
        |mut stdin| stdin.write_all(bytes),
    );
    let output = child.wait_with_output()?;
    write_result?;
    if !output.status.success() {
        bail!(
            "{program} exited with status {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(true)
}

fn run_clipboard_command(program: &str, args: &[&str], bytes: &[u8]) -> Result<()> {
    if try_clipboard_command(program, args, bytes)? {
        Ok(())
    } else {
        bail!("{program} is not available on this machine")
    }
}

fn copy_with_linux_fallbacks(
    preferred: ClipboardBackend,
    bytes: &[u8],
) -> Result<ClipboardBackend> {
    let chain: &[(ClipboardBackend, &str, &[&str])] = &[
        (ClipboardBackend::WlCopy, "wl-copy", &[]),
        (
            ClipboardBackend::Xclip,
            "xclip",
            &["-selection", "clipboard"],
        ),
        (ClipboardBackend::Xsel, "xsel", &["--clipboard", "--input"]),
    ];
    let start = match preferred {
        ClipboardBackend::WlCopy => 0,
        ClipboardBackend::Xclip => 1,
        _ => 2,
    };
    for (backend, program, args) in &chain[start..] {
        if try_clipboard_command(program, args, bytes)? {
            return Ok(*backend);
        }
    }
    check_osc52_size(bytes)?;
    write_osc52(ClipboardBackend::Osc52Direct, bytes)?;
    Ok(ClipboardBackend::Osc52Direct)
}

fn tmux_option(name: &str) -> Option<String> {
    let output = Command::new("tmux")
        .args(["show-options", "-gv", name])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if text.is_empty() { None } else { Some(text) }
}

/// Probe the running tmux server for its clipboard options. `None` when
/// tmux cannot answer, which selection treats as unverified.
#[must_use]
pub fn probe_tmux_caps() -> Option<TmuxClipboardCaps> {
    let caps = TmuxClipboardCaps {
        allow_passthrough: tmux_option("allow-passthrough"),
        set_clipboard: tmux_option("set-clipboard"),
    };
    if caps.allow_passthrough.is_none() && caps.set_clipboard.is_none() {
        None
    } else {
        Some(caps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_labels_name_each_backend() {
        assert_eq!(ClipboardBackend::Pbcopy.label(), "pbcopy");
        assert_eq!(ClipboardBackend::Osc52Direct.label(), "OSC 52");
        assert_eq!(
            ClipboardBackend::Osc52TmuxClipboard.label(),
            "OSC 52 (tmux clipboard)"
        );
    }
}
