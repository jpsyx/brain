//! The `measure` table of plan unit M1.8: the median of five runs of each
//! operation, on one remote mode. Reports durations and asserts on behavior.

use std::time::Duration;

use brain_sync::remote::{PutMode, Remote};
use brain_sync::{Capture, RelPath, StreamId, Work, layout};

use super::b2::{B2Run, Mode};
use super::measure::{content, done, median, ms, settle, sha256, stage_object, time};
use super::replica::{Replica, T0, workspace};

const RUNS: usize = 5;
const KB: usize = 1_024;

/// One operation's median.
pub struct Row {
    pub name: &'static str,
    pub median: Duration,
}

/// Every row of the table for `mode`. The two-replica row runs in `store`, a
/// run of its own, so the seeded heads of the other rows are not in its way.
pub fn run_all(run: &B2Run, store: &B2Run, mode: Mode) -> Vec<Row> {
    let mut rows = vec![start_to_first_call(run, mode)];
    rows.extend(transfers(run, mode));
    rows.push(two_replica_edit(store, mode));
    rows
}

/// Prints the table and the decision value P of M1.8.
pub fn report(plain: &[Row], crypt: &[Row]) {
    eprintln!("\n| Operation | Plain B2 (ms) | Crypt B2 (ms) |");
    eprintln!("| --- | ---: | ---: |");
    for (p, c) in plain.iter().zip(crypt) {
        eprintln!("| {} | {} | {} |", p.name, ms(p.median), ms(c.median));
    }
    let of = |name: &str| {
        plain
            .iter()
            .find(|row| row.name == name)
            .map_or(Duration::ZERO, |row| row.median)
    };
    let p = of(PUT_1) + of(SEGMENT) + of(HEAD);
    let verdict = if p < Duration::from_millis(1_500) {
        "under 1.5 s: continue"
    } else {
        "1.5 s or more: stop"
    };
    eprintln!(
        "\nP (plain: one-blob put_objects + segment put + head put) = {} ms, {verdict}",
        ms(p)
    );
}

const START: &str = "Daemon start to first call";
const LIST: &str = "`list(\"heads\")` with two heads";
const SEGMENT: &str = "Segment put (1 KB)";
const HEAD: &str = "Head put";
const PUT_1: &str = "`start_put_objects`, 1 blob";
const PUT_10: &str = "`start_put_objects`, 10 blobs";
const GET: &str = "Get (1 KB)";
const EDIT: &str = "Two-replica small edit, capture to materialized";

fn start_to_first_call(run: &B2Run, mode: Mode) -> Row {
    let samples = (0..RUNS)
        .map(|n| {
            let (elapsed, daemon) = time(|| {
                let daemon = run.daemon(mode, &format!("start-{n}"));
                daemon.list("heads").expect("the first call");
                daemon
            });
            drop(daemon);
            elapsed
        })
        .collect();
    Row {
        name: START,
        median: median(samples),
    }
}

/// The single-operation rows, on one warm daemon.
fn transfers(run: &B2Run, mode: Mode) -> Vec<Row> {
    let daemon = run.daemon(mode, "transfers");
    let dir = run.scratch(&format!("{}-transfers", mode.name()));
    let staging = run.scratch(&format!("{}-staging", mode.name()));
    let stream = StreamId(uuid::Uuid::new_v4());
    let tag = mode.name();
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("write a scratch file");
        path
    };
    let mut rows = Vec::new();

    for n in 0..2 {
        let other = StreamId(uuid::Uuid::new_v4());
        let src = file(&format!("seed-head-{n}"), b"{\"last_seq\":0}\n");
        done(
            &daemon,
            daemon.start_put(&src, &layout::head(&other), PutMode::Overwrite),
            "seed head",
        );
    }
    let lists = (0..RUNS)
        .map(|_| {
            let (elapsed, entries) = time(|| daemon.list("heads").expect("list heads"));
            assert_eq!(entries.len(), 2, "{tag}: two heads listed");
            elapsed
        })
        .collect();
    rows.push(Row {
        name: LIST,
        median: median(lists),
    });

    let mut segments = Vec::new();
    let puts = (1..=RUNS as u64)
        .map(|seq| {
            let bytes = content(&format!("{tag}-segment-{seq}"), KB);
            let key = layout::segment(&stream, seq, seq, &sha256(&bytes));
            let src = file(&format!("segment-{seq}"), &bytes);
            let (elapsed, ()) = time(|| {
                done(
                    &daemon,
                    daemon.start_put(&src, &key, PutMode::Immutable),
                    "segment put",
                );
            });
            segments.push((key, bytes));
            elapsed
        })
        .collect();
    rows.push(Row {
        name: SEGMENT,
        median: median(puts),
    });

    let heads = (1..=RUNS)
        .map(|seq| {
            let src = file("head", format!("{{\"last_seq\":{seq}}}\n").as_bytes());
            let (elapsed, ()) = time(|| {
                let started = daemon.start_put(&src, &layout::head(&stream), PutMode::Overwrite);
                done(&daemon, started, "head put");
            });
            elapsed
        })
        .collect();
    rows.push(Row {
        name: HEAD,
        median: median(heads),
    });

    for (name, count) in [(PUT_1, 1), (PUT_10, 10)] {
        let samples = (0..RUNS)
            .map(|n| {
                let names: Vec<String> = (0..count)
                    .map(|b| {
                        stage_object(&staging, &content(&format!("{tag}-{count}-{n}-{b}"), KB))
                    })
                    .collect();
                let (elapsed, ()) = time(|| {
                    done(
                        &daemon,
                        daemon.start_put_objects(&staging, &names),
                        "put objects",
                    );
                });
                for name in &names {
                    let key = format!("objects/{name}");
                    assert!(
                        daemon.stat(&key).expect("stat").is_some(),
                        "{tag}: {key} uploaded"
                    );
                }
                elapsed
            })
            .collect();
        rows.push(Row {
            name,
            median: median(samples),
        });
    }

    let gets = segments
        .iter()
        .enumerate()
        .map(|(n, (key, bytes))| {
            let dest = dir.join(format!("got-{n}"));
            let (elapsed, ()) = time(|| done(&daemon, daemon.start_get(key, &dest), "get"));
            assert_eq!(
                &std::fs::read(&dest).expect("read the get"),
                bytes,
                "{tag}: get bytes"
            );
            elapsed
        })
        .collect();
    rows.push(Row {
        name: GET,
        median: median(gets),
    });
    rows
}

/// A edits one file; the clock runs from A's capture until B has installed it.
fn two_replica_edit(run: &B2Run, mode: Mode) -> Row {
    let mut a = Replica::new(
        Box::new(run.daemon(mode, "replica-a")),
        workspace(8),
        "hw-a",
    );
    let mut b = Replica::new(
        Box::new(run.daemon(mode, "replica-b")),
        workspace(8),
        "hw-b",
    );
    a.write("note.md", "seed\n", T0);
    settle(&mut a, Work::all());
    settle(&mut b, Work::all());
    assert_eq!(
        b.read("note.md").as_deref(),
        Some("seed\n"),
        "{}: seeded",
        mode.name()
    );

    let path = RelPath::new("note.md").expect("a path");
    let push = Work {
        capture: Capture::Hints,
        publish: true,
        discover: false,
        materialize: false,
        confirm_deletes: false,
    };
    let pull = Work {
        capture: Capture::None,
        publish: false,
        discover: true,
        materialize: true,
        confirm_deletes: false,
    };
    let samples = (1..=RUNS)
        .map(|n| {
            let text = format!("edit {n}\n");
            a.write(
                "note.md",
                &text,
                T0 + i64::try_from(n).expect("small") * 1_000,
            );
            let (elapsed, ()) = time(|| {
                a.engine.hint(std::slice::from_ref(&path)).expect("hint");
                let pushed = settle(&mut a, push);
                assert_eq!(pushed.published, 1, "{}: A published the edit", mode.name());
                settle(&mut b, pull);
            });
            assert_eq!(
                b.read("note.md"),
                Some(text),
                "{}: B has the edit",
                mode.name()
            );
            elapsed
        })
        .collect();
    Row {
        name: EDIT,
        median: median(samples),
    }
}
