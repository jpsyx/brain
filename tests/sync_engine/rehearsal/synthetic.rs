//! A synthetic workspace root for trying the rehearsal (plan unit M6.6):
//! 2,000 small files of invented content across nested directories, with a
//! task store, project metadata and notes, plus one 200 MiB file of
//! pseudo-random bytes. Written only where `BRAIN_REHEARSAL_GENERATE` says.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use brain::users::{USERS_SCHEMA_VERSION, User, UserId, Users, UsersStore};
use brain::workspace::{WorkspaceContext, WorkspaceId, WorkspaceManifest, WorkspaceName};

use crate::support::{HABITS_HEADER, TASKS_HEADER, listing};

const SMALL_FILES: usize = 2_000;
const BIG_BYTES: usize = 200 * 1024 * 1024;
const WORKSPACE_ID: &str = "3b9c5a1e-7d24-4f60-9a8b-2c1d0e5f6a7b";
const USER: &str = "avery";
const PROJECTS: [&str; 3] = ["garden-shed", "reading-list", "bike-tuneup"];
const SHELVES: [&str; 4] = ["areas", "resources", "archive", "projects"];
const TOPICS: [&str; 6] = ["kitchen", "travel", "budget", "fitness", "music", "letters"];
const WORDS: [&str; 16] = [
    "maple", "lantern", "harbor", "pebble", "quilt", "orchard", "meadow", "cobalt", "thistle",
    "ember", "willow", "saffron", "granite", "violet", "juniper", "tide",
];

/// A fast, seeded pseudo-random byte stream (xorshift64).
pub struct Noise(u64);

impl Noise {
    pub const fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn fill(&mut self, bytes: &mut [u8]) {
        for chunk in bytes.chunks_mut(8) {
            let word = self.next().to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % bound as u64).expect("below a usize")
    }
}

/// Writes the synthetic root into `root`, which must be new or empty.
pub fn generate(root: &Path) {
    assert!(
        std::fs::read_dir(root).map_or(true, |mut entries| entries.next().is_none()),
        "BRAIN_REHEARSAL_GENERATE must name a new or empty directory"
    );
    std::fs::create_dir_all(root).expect("the synthetic root");
    let home = tempfile::tempdir().expect("a scratch home");
    workspace(root, home.path());
    let mut noise = Noise::new(0x00c0_ffee);
    tasks(root, &mut noise);
    for name in [
        ".DS_Store",
        "areas/.DS_Store",
        "resources/kitchen/.DS_Store",
    ] {
        write(root, name, b"\0\0\0\x01Bud1 invented");
    }
    let mut n = listing(root).len();
    while n < SMALL_FILES {
        let shelf = SHELVES[noise.below(SHELVES.len())];
        let topic = TOPICS[noise.below(TOPICS.len())];
        let depth = noise.below(3);
        let mut path = if shelf == "projects" {
            format!("projects/{}/notes", PROJECTS[noise.below(PROJECTS.len())])
        } else {
            format!("{shelf}/{topic}")
        };
        for level in 0..depth {
            let _ = write!(path, "/{}-{level}", WORDS[noise.below(WORDS.len())]);
        }
        write(
            root,
            &format!("{path}/note-{n:04}.md"),
            &note(&mut noise, n),
        );
        n += 1;
    }
    big(
        &root.join("resources/media/field-recording.bin"),
        &mut noise,
    );
}

fn workspace(root: &Path, home: &Path) {
    let id = WorkspaceId::parse(WORKSPACE_ID).expect("a UUID");
    WorkspaceManifest::new(id)
        .write_new(root)
        .expect("the workspace manifest");
    let name = WorkspaceName::parse("synthetic").expect("a workspace name");
    let workspace = WorkspaceContext::new(home, id, name, root, USER, home).expect("the workspace");
    UsersStore::save(
        &workspace,
        &Users {
            schema_version: USERS_SCHEMA_VERSION,
            users: vec![User {
                id: UserId::parse(USER).expect("a user ID"),
                name: "Avery".to_owned(),
                phones: Vec::new(),
                emails: Vec::new(),
                response_email: None,
            }],
        },
    )
    .expect("the users");
    brain::personalization::store::save_persona(
        &workspace,
        USER,
        &brain::personalization::persona::Persona {
            role: "gardener".to_owned(),
            ..brain::personalization::persona::Persona::default()
        },
    )
    .expect("the persona");
}

/// Twelve tasks, a third in each project, and each project's metadata
/// listing them as Brain derives it.
fn tasks(root: &Path, noise: &mut Noise) {
    let mut table = TASKS_HEADER.to_owned();
    let mut lists: [Vec<String>; 3] = Default::default();
    for n in 1..=12 {
        let project = (n - 1) % PROJECTS.len();
        let id = format!("T{n}");
        let name = format!(
            "Sort the {} {}",
            WORDS[noise.below(16)],
            WORDS[noise.below(16)]
        );
        let uuid = format!("6f1d2c3b-4a59-4e8d-9c7b-{n:012}");
        let row: Vec<&str> = TASKS_HEADER
            .trim_end()
            .split(',')
            .map(|column| match column {
                "task_uuid" => uuid.as_str(),
                "task_id" => id.as_str(),
                "task_name" => name.as_str(),
                "task_type" => "personal",
                "status" => "todo",
                "priority" => "p2",
                "project" => PROJECTS[project],
                "created_date" | "last_touched" => "2026-11-01",
                _ => "",
            })
            .collect();
        table.push_str(&row.join(","));
        table.push('\n');
        lists[project].push(id);
    }
    write(root, "tasks/tasks.csv", table.as_bytes());
    write(root, "tasks/habits.csv", HABITS_HEADER.as_bytes());
    write(root, "tasks/.tasks_next_id", b"13\n");
    write(root, "tasks/.habits_next_id", b"1\n");
    for (project, mut ids) in PROJECTS.into_iter().zip(lists) {
        ids.sort();
        let metadata = serde_json::json!({
            "name": project,
            "title": project.replace('-', " "),
            "status": "active",
            "tasks": ids,
        });
        let mut bytes = serde_json::to_vec_pretty(&metadata).expect("metadata");
        bytes.push(b'\n');
        write(root, &format!("projects/{project}/.METADATA.json"), &bytes);
        let readme = format!("# {project}\n\nAn invented project.\n");
        write(
            root,
            &format!("projects/{project}/README.md"),
            readme.as_bytes(),
        );
    }
}

/// An invented note of 200 bytes to 8 KiB.
fn note(noise: &mut Noise, n: usize) -> Vec<u8> {
    let target = 200 + noise.below(8 * 1024 - 200);
    let mut text = format!("# Note {n}\n\n");
    while text.len() < target {
        text.push_str(WORDS[noise.below(WORDS.len())]);
        text.push(if noise.below(12) == 0 { '\n' } else { ' ' });
    }
    text.push('\n');
    text.into_bytes()
}

fn big(path: &Path, noise: &mut Noise) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
    let mut file = std::io::BufWriter::new(std::fs::File::create(path).expect("the big file"));
    let mut chunk = vec![0; 1024 * 1024];
    for _ in 0..BIG_BYTES / chunk.len() {
        noise.fill(&mut chunk);
        file.write_all(&chunk).expect("the big file's bytes");
    }
    file.flush().expect("the big file written");
}

fn write(root: &Path, path: &str, bytes: &[u8]) {
    let full = root.join(path);
    std::fs::create_dir_all(full.parent().expect("a parent")).expect("a directory");
    std::fs::write(full, bytes).expect("a synthetic file");
}
