//! The metadata adapter inside two engines that share a `MemoryRemote`:
//! keys merge independently, a document's removal travels, and a project's
//! derived `tasks` list never does, while another document's `tasks` key
//! does.

use std::collections::BTreeMap;
use std::fs;

use brain_sync::table::{Cells, TableAdapter};

use super::super::ordered_json::parse_object;
use super::mac::{Mac, NOW_MS, pair, settle};
use super::metadata::meta;
use super::metadata_numbers::NUMBERS;
use super::{rel, text};
use crate::sync::v2::table::MetadataTable;

const AREA: &str = "areas/garden/.METADATA.json";
const KITCHEN: &str = "projects/kitchen-garden/.METADATA.json";
const PAPER: &str = "resources/soil/paper/.METADATA.json";

const PROJECT: &str = "{\n  \"name\": \"kitchen-garden\",\n  \"title\": \"Kitchen garden\",\n  \"status\": \"in-progress\",\n  \"tasks\": [\n    \"T1\"\n  ]\n}\n";
const PLAIN: &str = "{\n  \"title\": \"Garden\",\n  \"status\": \"in-progress\"\n}\n";

fn cells(mac: &Mac, path: &str) -> Option<Cells> {
    MetadataTable::new(&mac.workspace.context)
        .read(&mac.workspace.root(), &rel(path))
        .expect("a valid document")
}

/// Both Macs hold `content` at `path`, written on `a` first.
fn share(a: &mut Mac, b: &mut Mac, path: &str, content: &str) {
    a.workspace.write(path, content);
    a.sync();
    b.sync();
    assert_eq!(cells(b, path), cells(a, path));
    assert!(cells(b, path).is_some(), "{path} did not reach b");
}

#[test]
fn two_replicas_changing_different_keys_keep_both() {
    let (mut a, mut b) = pair();
    share(&mut a, &mut b, KITCHEN, PROJECT);
    a.replace(KITCHEN, "\"in-progress\"", "\"done\"");
    b.replace(KITCHEN, "\"Kitchen garden\"", "\"Herb garden\"");
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let held = cells(mac, KITCHEN).expect("the document");
        assert_eq!(held.get(&meta(KITCHEN, "status")), Some(&text("\"done\"")));
        assert_eq!(
            held.get(&meta(KITCHEN, "title")),
            Some(&text("\"Herb garden\""))
        );
        assert_eq!(held.len(), 3);
    }
}

#[test]
fn deleting_the_file_removes_it_on_the_other_replica() {
    let (mut a, mut b) = pair();
    share(&mut a, &mut b, AREA, PLAIN);
    a.delete(AREA);
    settle(&mut a, &mut b);
    assert_eq!(b.workspace.read(AREA), None);
    assert_eq!(a.workspace.read(AREA), None);
}

#[test]
fn a_newer_key_edit_brings_a_deleted_document_back() {
    let (mut a, mut b) = pair();
    share(&mut a, &mut b, AREA, PLAIN);
    // A deletes the document at NOW_MS. B, apart, edits one key later.
    a.delete(AREA);
    a.sync();
    b.clock.set(NOW_MS + 10_000);
    b.replace(AREA, "\"in-progress\"", "\"done\"");
    b.touch(AREA, NOW_MS + 5_000);
    b.sync();
    settle(&mut a, &mut b);
    let back = "{\n  \"status\": \"done\"\n}\n";
    assert_eq!(a.workspace.read(AREA).as_deref(), Some(back));
    assert_eq!(b.workspace.read(AREA).as_deref(), Some(back));
}

#[test]
fn resource_metadata_merges_the_same_way() {
    let (mut a, mut b) = pair();
    let resource =
        "{\n  \"title\": \"Soil biology\",\n  \"year\": 2019,\n  \"tags\": [\"soil\"]\n}\n";
    share(&mut a, &mut b, PAPER, resource);
    a.replace(PAPER, "2019", "2020");
    // B's copy was written by the adapter, one list item per line.
    b.replace(PAPER, "\"soil\"", "\"soil\", \"compost\"");
    settle(&mut a, &mut b);
    let expected: Cells = [
        (meta(PAPER, "title"), text("\"Soil biology\"")),
        (meta(PAPER, "year"), text("2020")),
        (meta(PAPER, "tags"), text("[\"soil\",\"compost\"]")),
    ]
    .into_iter()
    .collect();
    assert_eq!(cells(&a, PAPER), Some(expected.clone()));
    assert_eq!(cells(&b, PAPER), Some(expected));
}

#[test]
fn a_tasks_only_change_publishes_nothing() {
    let (mut a, mut b) = pair();
    share(&mut a, &mut b, KITCHEN, PROJECT);
    settle(&mut a, &mut b);
    let before = b.workspace.read(KITCHEN);
    a.replace(KITCHEN, "\"T1\"", "\"T1\", \"T77\"");
    let report = a.sync();
    assert_eq!(report.published, 0, "{report:?}");
    assert_eq!(a.candidates(&meta(KITCHEN, "tasks")), 0);
    b.sync();
    assert_eq!(b.workspace.read(KITCHEN), before);
}

/// Plan unit M6.7b, RC1b: only a project's list is derived. Another
/// document's `tasks` key reaches the other Mac and merges like any key.
#[test]
fn another_documents_tasks_key_travels_like_any_key() {
    let (mut a, mut b) = pair();
    let area = "{\n  \"name\": \"garden\",\n  \"tasks\": [\n    \"T9\"\n  ]\n}\n";
    share(&mut a, &mut b, AREA, area);
    assert_eq!(b.workspace.read(AREA).as_deref(), Some(area));
    a.replace(AREA, "\"T9\"", "\"T9\", \"T10\"");
    b.replace(AREA, "\"garden\"", "\"herbs\"");
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let held = cells(mac, AREA).expect("the document");
        assert_eq!(
            held.get(&meta(AREA, "tasks")),
            Some(&text("[\"T9\",\"T10\"]"))
        );
        assert_eq!(held.get(&meta(AREA, "name")), Some(&text("\"herbs\"")));
    }
}

#[test]
fn archiving_a_project_leaves_no_document_behind() {
    let (mut a, mut b) = pair();
    // Keys sorted and the list the task table gives, so a Mac that creates
    // the document lays out the same bytes.
    let project = "{\n  \"name\": \"kitchen-garden\",\n  \"status\": \"done\",\n  \"tasks\": [\n    \"T1\",\n    \"T2\",\n    \"T3\"\n  ]\n}\n";
    let archived = "archive/projects/kitchen-garden/.METADATA.json";
    share(&mut a, &mut b, KITCHEN, project);
    let root = a.workspace.root();
    fs::create_dir_all(root.join("archive/projects")).expect("create the archive");
    fs::rename(
        root.join("projects/kitchen-garden"),
        root.join("archive/projects/kitchen-garden"),
    )
    .expect("archive the project");
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        assert_eq!(mac.workspace.read(KITCHEN), None);
        assert_eq!(mac.workspace.read(archived).as_deref(), Some(project));
    }
}

#[test]
fn verbatim_numbers_reach_the_other_replica_unchanged() {
    let (mut a, mut b) = pair();
    share(&mut a, &mut b, PAPER, NUMBERS);
    b.replace(PAPER, "\"count\": 3", "\"count\": 4");
    settle(&mut a, &mut b);
    let values = |mac: &Mac| -> BTreeMap<String, String> {
        let file = mac.workspace.read(PAPER).expect("the document");
        parse_object(file.as_bytes())
            .expect("an object")
            .into_iter()
            .map(|(key, value)| (key, value.get().to_owned()))
            .collect()
    };
    assert_eq!(values(&a), values(&b));
    let held = values(&a);
    assert_eq!(held["version"], "1.0");
    assert_eq!(held["id"], "98765432109876543210");
    assert_eq!(
        held["nested"],
        "{\"scores\": [1.5, 2.25], \"b\": {\"c\": 0.1}}"
    );
    assert_eq!(held["count"], "4");
}
