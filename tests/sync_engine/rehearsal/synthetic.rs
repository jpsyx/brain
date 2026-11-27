//! A synthetic workspace root for trying the rehearsal (plan unit M6.6):
//! 2,000 small files of invented content across nested directories, with a
//! task store whose rows are not in `task_uuid` order and that holds a
//! display ID twice, tasks without one and a habit occurrence twice (unit
//! M6.7d), metadata in the layouts Brain's writers and people leave (unit
//! M6.7a), the instructions an older Brain wrote and notes, plus one
//! 200 MiB file of pseudo-random bytes. Written only where
//! `BRAIN_REHEARSAL_GENERATE` says.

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
    brain_files(root);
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

/// Twelve tasks with random `task_uuid`s, so the file's row order is not
/// their order, a third in each project, and each project's metadata
/// listing them as Brain derives it, in the layouts Brain's writers and
/// people leave (see [`metadata`]). Besides, as Brain's own task writers
/// leave them (unit M6.7d): a second task with the display ID `T5`, two
/// tasks with none, and a habit occurrence held twice.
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
        table.push_str(&task(&random_uuid(noise), &id, &name, PROJECTS[project]));
        lists[project].push(id);
    }
    for id in ["T5", "", ""] {
        table.push_str(&task(&random_uuid(noise), id, "Tidy the porch", ""));
    }
    write(root, "tasks/tasks.csv", table.as_bytes());
    let mut habits = HABITS_HEADER.to_owned();
    for (id, name, due) in [
        ("H1", "Stretch", "2026-11-27"),
        ("H2", "Stretch", "2026-11-27"),
        ("H3", "Read a chapter", "2026-11-26"),
    ] {
        habits.push_str(&habit(&random_uuid(noise), id, name, due));
    }
    write(root, "tasks/habits.csv", habits.as_bytes());
    write(root, "tasks/.tasks_next_id", b"13\n");
    write(root, "tasks/.habits_next_id", b"4\n");
    let layouts = [Layout::Created, Layout::LegacySync, Layout::ByHand];
    for ((project, mut ids), layout) in PROJECTS.into_iter().zip(lists).zip(layouts) {
        ids.sort();
        let path = format!("projects/{project}");
        write(
            root,
            &format!("{path}/.METADATA.json"),
            &project_metadata(project, &path, &ids, layout),
        );
        let readme = format!("# {project}\n\nAn invented project.\n");
        write(root, &format!("{path}/README.md"), readme.as_bytes());
    }
    metadata(root);
}

/// The layouts a project's `.METADATA.json` is found in.
#[derive(Clone, Copy)]
enum Layout {
    /// `brain project create` (`project::model::save`): the struct's field
    /// order, `tasks` always present.
    Created,
    /// The legacy sync's rewrite (`rewrite_project_metadata`): keys sorted,
    /// `tasks` among them.
    LegacySync,
    /// By hand: four spaces, a unicode escape, no trailing newline.
    ByHand,
}

/// A project record in the struct's field order.
#[derive(serde::Serialize)]
struct Created<'a> {
    name: &'a str,
    namespace: &'a str,
    title: &'a str,
    status: &'a str,
    priority: &'a str,
    due: &'a str,
    directory: &'a str,
    tasks: &'a [String],
}

fn project_metadata(name: &str, directory: &str, tasks: &[String], layout: Layout) -> Vec<u8> {
    let title = name.replace('-', " ");
    let mut text = match layout {
        Layout::Created => serde_json::to_string_pretty(&Created {
            name,
            namespace: "home",
            title: &title,
            status: "in-progress",
            priority: "p2",
            due: "none",
            directory,
            tasks,
        })
        .expect("metadata"),
        Layout::LegacySync => serde_json::to_string_pretty(&serde_json::json!({
            "name": name,
            "title": title,
            "status": "in-progress",
            "tasks": tasks,
        }))
        .expect("metadata"),
        Layout::ByHand => {
            let tasks = serde_json::to_string(tasks).expect("a list");
            return format!(
                "{{\n    \"title\": \"{title} caf\\u00e9\",\n    \"name\": \"{name}\",\n    \"tasks\": {tasks}\n}}"
            )
            .into_bytes();
        }
    };
    text.push('\n');
    text.into_bytes()
}

/// Metadata without linked tasks: projects as `brain project create`
/// leaves them (an empty `tasks` list, active and archived), one with no
/// `tasks` key, an area document that carries a `tasks` key of its own, and
/// resource documents in insertion order and in the adapter's own layout.
fn metadata(root: &Path) {
    for (path, layout) in [
        ("projects/paint-fence", Layout::Created),
        ("archive/projects/old-car", Layout::Created),
        ("archive/projects/tax-return", Layout::LegacySync),
    ] {
        let name = path.rsplit('/').next().expect("a name");
        let bytes = project_metadata(name, path, &[], layout);
        write(root, &format!("{path}/.METADATA.json"), &bytes);
    }
    let documents: [(&str, &str); 4] = [
        (
            "projects/plant-herbs",
            "{\n  \"name\": \"plant-herbs\",\n  \"title\": \"plant herbs\"\n}\n",
        ),
        (
            "areas/kitchen",
            "{\n  \"name\": \"kitchen\",\n  \"tasks\": [\n    \"T2\"\n  ]\n}\n",
        ),
        (
            "resources/travel",
            "{\n  \"title\": \"Travel\",\n  \"type\": \"note\",\n  \"tags\": [\"maps\", \"trains\"]\n}\n",
        ),
        (
            "resources/music",
            "{\n  \"tags\": [\n    \"scales\"\n  ],\n  \"title\": \"Music\"\n}\n",
        ),
    ];
    for (path, text) in documents {
        write(root, &format!("{path}/.METADATA.json"), text.as_bytes());
    }
}

fn random_uuid(noise: &mut Noise) -> String {
    let mut bytes = [0; 16];
    noise.fill(&mut bytes);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// A task row in every column of the task header.
fn task(uuid: &str, id: &str, name: &str, project: &str) -> String {
    row(TASKS_HEADER, |column| match column {
        "task_uuid" => uuid,
        "task_id" => id,
        "task_name" => name,
        "task_type" => "personal",
        "status" => "todo",
        "priority" => "p2",
        "project" => project,
        "created_date" | "last_touched" => "2026-11-01",
        _ => "",
    })
}

/// A daily habit occurrence in every column of the habit header.
fn habit(uuid: &str, id: &str, name: &str, due: &str) -> String {
    row(HABITS_HEADER, |column| match column {
        "task_uuid" => uuid,
        "task_id" => id,
        "task_name" => name,
        "status" => "not_started",
        "priority" => "p2",
        "due_date" => due,
        "recur_interval" => "1",
        "recur_unit" => "days",
        "created_date" | "last_touched" => "2026-11-01",
        _ => "",
    })
}

fn row<'a>(header: &str, cell: impl Fn(&str) -> &'a str) -> String {
    let cells: Vec<&str> = header.trim_end().split(',').map(cell).collect();
    format!("{}\n", cells.join(","))
}

/// The files a workspace an older Brain set up holds beside its notes: the
/// instructions it wrote, a `CLAUDE.md` of the owner's, and a skill
/// extension source.
fn brain_files(root: &Path) {
    write(
        root,
        "AGENTS.md",
        include_bytes!("../../../templates/workspace/legacy/AGENTS-v0.105.3.md"),
    );
    write(root, "CLAUDE.md", b"Read AGENTS.md first.\n");
    write(
        root,
        ".config/extensions/todo.md",
        b"[todo:linear-backlog]\nKeep the shed list short.\n",
    );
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
