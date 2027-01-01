//! What a pane shows after its child printed.

use super::*;

#[test]
fn a_pane_scrolled_back_past_its_height_still_shows_one_screen_of_rows() {
    let pty = run_and_settle("seq 1 200", 5, 20);

    pty.scroll_up(50);

    let contents = pty.contents();
    let rows: Vec<&str> = contents.lines().collect();
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(rows.first(), Some(&"147"));
    assert_eq!(rows.last(), Some(&"151"));
}

#[test]
fn a_character_cut_short_by_the_end_of_output_takes_one_placeholder() {
    for (command, expected) in [
        ("printf 'abc\\303'", "abc\u{fffd}"),
        ("printf 'abc\\342\\202'", "abc\u{fffd}"),
        ("printf 'abc\\360\\237\\230'", "abc\u{fffd}"),
        ("printf 'abc\\342\\202X'", "abc\u{fffd}X"),
        ("printf 'abc\\357\\277\\275'", "abc\u{fffd}"),
        (
            "printf 'abc\\342'; sleep 0.05; printf '\\202\\254'",
            "abc\u{20ac}",
        ),
        ("printf 'abc\\200'", "abc"),
        ("printf 'abc'", "abc"),
        ("true", ""),
    ] {
        let pty = run_and_settle(command, 4, 24);

        assert_eq!(pty.contents().trim_end(), expected, "{command}");
    }
}

#[test]
fn a_pane_narrowed_across_a_wide_character_keeps_showing_output() {
    let mut pty = PtyPane::spawn_shell_command_with_env(
        "stty -echo; printf '\\033[1;79H\\342\\230\\260'; read line; printf '\\r\\033[Kok'",
        &[],
        Path::new("."),
        5,
        80,
    )
    .expect("spawn pty");
    let shows = |pty: &PtyPane, text: &str| {
        (0..300).any(|_| {
            thread::sleep(Duration::from_millis(10));
            pty.contents().contains(text)
        })
    };
    assert!(shows(&pty, "\u{2630}"));

    pty.resize(5, 79);
    pty.send(b"\n".to_vec());

    assert!(shows(&pty, "ok"), "{:?}", pty.contents());
}
