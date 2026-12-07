use brain::clipboard::{
    ClipboardBackend, ClipboardEnv, MAX_OSC52_RAW_BYTES, TmuxClipboardCaps, copy_text_in,
    encode_osc52_direct, encode_osc52_tmux_passthrough, select_clipboard_backend,
};

fn local(os: &str) -> ClipboardEnv {
    ClipboardEnv {
        os: os.to_owned(),
        ..ClipboardEnv::default()
    }
}

fn caps(allow: Option<&str>, set: Option<&str>) -> TmuxClipboardCaps {
    TmuxClipboardCaps {
        allow_passthrough: allow.map(str::to_owned),
        set_clipboard: set.map(str::to_owned),
    }
}

#[test]
fn local_macos_uses_pbcopy() {
    assert_eq!(
        select_clipboard_backend(&local("macos"), None),
        Ok(ClipboardBackend::Pbcopy)
    );
}

#[test]
fn ssh_connection_uses_osc52_direct() {
    let mut env = local("macos");
    env.ssh_connection = Some("client 22 host 22".to_owned());
    assert_eq!(
        select_clipboard_backend(&env, None),
        Ok(ClipboardBackend::Osc52Direct)
    );
}

#[test]
fn ssh_tty_uses_osc52_direct() {
    let mut env = local("linux");
    env.ssh_tty = Some("/dev/pts/3".to_owned());
    assert_eq!(
        select_clipboard_backend(&env, None),
        Ok(ClipboardBackend::Osc52Direct)
    );
}

#[test]
fn empty_ssh_values_stay_local() {
    let mut env = local("macos");
    env.ssh_connection = Some(String::new());
    env.ssh_tty = Some(String::new());
    env.tmux = Some(String::new());
    assert_eq!(
        select_clipboard_backend(&env, None),
        Ok(ClipboardBackend::Pbcopy)
    );
}

#[test]
fn tmux_allow_passthrough_on_or_all_uses_passthrough() {
    for allow in ["on", "all"] {
        let mut env = local("linux");
        env.tmux = Some("/tmp/tmux,1,0".to_owned());
        assert_eq!(
            select_clipboard_backend(&env, Some(&caps(Some(allow), Some("off")))),
            Ok(ClipboardBackend::Osc52TmuxPassthrough),
            "allow-passthrough={allow}"
        );
    }
}

#[test]
fn tmux_set_clipboard_on_or_external_uses_tmux_clipboard() {
    for set in ["on", "external"] {
        let mut env = local("linux");
        env.tmux = Some("/tmp/tmux,1,0".to_owned());
        assert_eq!(
            select_clipboard_backend(&env, Some(&caps(Some("off"), Some(set)))),
            Ok(ClipboardBackend::Osc52TmuxClipboard),
            "set-clipboard={set}"
        );
    }
}

#[test]
fn tmux_both_off_fails_honestly() {
    let mut env = local("linux");
    env.tmux = Some("/tmp/tmux,1,0".to_owned());
    let error = select_clipboard_backend(&env, Some(&caps(Some("off"), Some("off"))))
        .expect_err("both off must fail");
    assert!(error.contains("tmux"), "{error}");
}

#[test]
fn tmux_unprobed_uses_unverified_passthrough() {
    let mut env = local("linux");
    env.tmux = Some("/tmp/tmux,1,0".to_owned());
    assert_eq!(
        select_clipboard_backend(&env, None),
        Ok(ClipboardBackend::Osc52TmuxPassthroughUnverified)
    );
    assert_eq!(
        select_clipboard_backend(&env, Some(&caps(None, None))),
        Ok(ClipboardBackend::Osc52TmuxPassthroughUnverified)
    );
}

#[test]
fn term_dumb_over_ssh_or_tmux_fails() {
    let mut ssh_env = local("linux");
    ssh_env.ssh_connection = Some("x".to_owned());
    ssh_env.term = Some("dumb".to_owned());
    assert!(select_clipboard_backend(&ssh_env, None).is_err());

    let mut tmux_env = local("linux");
    tmux_env.tmux = Some("/tmp/tmux,1,0".to_owned());
    tmux_env.term = Some("dumb".to_owned());
    assert!(
        select_clipboard_backend(&tmux_env, Some(&caps(Some("on"), None))).is_err()
    );
}

#[test]
fn local_linux_prefers_wayland_then_x11_then_osc52() {
    let mut wayland = local("linux");
    wayland.wayland_display = Some("wayland-1".to_owned());
    wayland.display = Some(":0".to_owned());
    assert_eq!(
        select_clipboard_backend(&wayland, None),
        Ok(ClipboardBackend::WlCopy)
    );

    let mut x11 = local("linux");
    x11.display = Some(":0".to_owned());
    assert_eq!(
        select_clipboard_backend(&x11, None),
        Ok(ClipboardBackend::Xclip)
    );

    assert_eq!(
        select_clipboard_backend(&local("linux"), None),
        Ok(ClipboardBackend::Osc52Direct)
    );
}

#[test]
fn osc52_encoders_emit_exact_bytes() {
    assert_eq!(
        encode_osc52_direct(b"hello"),
        b"\x1b]52;c;aGVsbG8=\x07".to_vec()
    );
    assert_eq!(
        encode_osc52_tmux_passthrough(b"hello"),
        b"\x1bPtmux;\x1b\x1b]52;c;aGVsbG8=\x07\x1b\\".to_vec()
    );
    assert_eq!(encode_osc52_direct(b""), b"\x1b]52;c;\x07".to_vec());
}

#[test]
fn oversized_osc52_payload_fails_with_a_clear_error() {
    assert_eq!(MAX_OSC52_RAW_BYTES, 74_000);
    let mut env = local("linux");
    env.ssh_connection = Some("x".to_owned());
    let text = "x".repeat(MAX_OSC52_RAW_BYTES + 1);
    let error = copy_text_in(&env, None, &text).expect_err("oversized OSC 52 must fail");
    let message = error.to_string();
    assert!(message.contains("74"), "{message}");
}
