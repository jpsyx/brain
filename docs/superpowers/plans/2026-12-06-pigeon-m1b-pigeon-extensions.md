# Pigeon M1b: Extensions and Eval Suite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give Pigeon a brain-specific prompt, injected facts, eight typed tools, a guard, and a repeatable eval suite, so everyday brain requests take one or two model calls on a small model.

**Architecture:** Each pi extension in `pigeon/extensions/` is a thin shell. Every decision lives in a pure or dependency-injected function under `pigeon/src/` with a Vitest test written first. Tools never hold brain logic: they normalize arguments, run one `brain` command through an injected runner, and shape its output. The eval suite drives the real launcher headless against a seeded sandbox workspace.

**Tech Stack:** TypeScript run by Node 22.19+ type stripping (no build step), pi coding agent 1.8.0 extension API, TypeBox 1.3 for tool schemas, Vitest 4, pnpm 10.

**Verified:** every file in this plan was extracted from this document into a scratch copy of `pigeon/`, where `pnpm type-check` passed and all 127 tests passed. The extensions were loaded in a real headless run, and the eval runner was run end to end on six scenarios against the current `brain`. Scenarios that need the M1a commands (recall, counts, relative dates) were not run.

**Spec:** [`docs/superpowers/specs/2026-12-06-pigeon-agent-design.md`](../specs/2026-12-06-pigeon-agent-design.md), sections 6.2, 6.3, 7, 9, 11.

**Depends on:** [`2026-12-06-pigeon-m1a-brain-commands.md`](2026-12-06-pigeon-m1a-brain-commands.md). Tasks 1 to 12 here need only the JSON shapes fixed in the spec and use fake runners in tests. Tasks 13 to 17 run the real binary and need M1a built at `target/release/brain`.

---

## Ground rules for every task

- Work in `pigeon/`. Run commands from that directory unless a step says otherwise.
- `export AIVIARY_DIR=<your aiviary checkout>` before any `pnpm add` or `pnpm install`, so the core package is relinked (see `docs/pigeon.md`).
- Red, then green: run the new test and watch it fail for the stated reason before writing the implementation.
- Code style matches the existing files: `import type` for types, relative imports carry `.ts`, only erasable TypeScript syntax (no enums, no parameter properties), exported functions carry a JSDoc comment, private helpers start with `_`.
- The repository is public. Test data is generic and fictional.
- No em dashes in prose or comments.
- Commit messages end with `Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>`.
- Pigeon-only commits do not touch `Cargo.toml`, following the earlier `pigeon/` commits. The crate version is bumped once when the branch is merged.

## File structure

| File | Responsibility |
| --- | --- |
| `pigeon/package.json`, `tsconfig.json`, `vitest.config.ts` | Type-check and test `extensions/` and `evals/`; add the schema library; the `eval` script |
| `pigeon/SYSTEM.md` | Deleted. Its content moves into `src/prompt/identity.ts` |
| `src/brain/runBrain.ts` | Run one `brain` command, never reject |
| `src/brain/shapes.ts` | Types and tolerant parsers for brain's JSON output |
| `src/brain/stats.ts` | Load `brain stats --json` |
| `src/brain/root.ts` | Resolve the workspace root |
| `src/prompt/identity.ts` | Pigeon's preamble and rules text |
| `src/prompt/facts.ts` | The `<workspace>` section and the per-request facts message |
| `src/tools/names.ts` | The tool names, in one place |
| `src/tools/normalize.ts` | Forgiving argument normalizers |
| `src/tools/stringEnum.ts` | A typed string enum that emits a plain `enum` schema |
| `src/tools/format.ts` | Result formatting helpers |
| `src/tools/result.ts` | The tool result envelope |
| `src/tools/tasks.ts` | Schemas and logic for the five task tools |
| `src/tools/notes.ts` | Schemas and logic for `notes_search` and `note_append` |
| `src/tools/projects.ts` | Schema and logic for `projects_list` |
| `src/guard/protectedPath.ts` | Which workspace paths are generated and must not be hand edited |
| `src/testing/fakePi.ts` | A minimal stand-in for pi's extension API, for tests |
| `src/genericContent.test.ts` | Fails if workspace-specific terms appear in Pigeon |
| `extensions/prompt.ts` | Installs the preamble and rules |
| `extensions/context.ts` | Injects the workspace section and the facts message |
| `extensions/tasks.ts`, `notes.ts`, `projects.ts` | Register the tools |
| `extensions/guard.ts` | Blocks hand edits to generated files |
| `evals/dates.ts` | Date helpers for seeds and checks |
| `evals/sandbox.ts` | Isolated, seeded, restorable workspace |
| `evals/checks.ts`, `evals/scenarios.ts` | The scripted requests and their checks |
| `evals/metrics.ts` | Turn pi's JSON event stream into numbers |
| `evals/report.ts` | Aggregate, compare against targets, print |
| `evals/models.ts` | Provider files for the temporary Pigeon home |
| `evals/run.ts` | The `pnpm eval` entry point |

---

### Task 1: Tooling for extensions and evals

**Files:**
- Modify: `pigeon/package.json`
- Modify: `pigeon/tsconfig.json`
- Modify: `pigeon/vitest.config.ts`

- [ ] **Step 1: Add the schema library pi provides at runtime, pinned to pi 1.8.0's version**

Run:

```sh
pnpm add -D --save-exact typebox@1.3.27
```

Expected: `typebox` appears under `devDependencies`, and the last lines report `@avandar/aiviary-core is linked`.

It is a dev dependency on purpose: pi maps the `typebox` import to its own copy when it loads an extension, so the package is needed only for type-checking and tests.

- [ ] **Step 2: Add the eval script**

In `pigeon/package.json`, inside `"scripts"`, add this line after `"dev"`:

```json
    "eval": "node evals/run.ts",
```

- [ ] **Step 3: Type-check the new directories**

In `pigeon/tsconfig.json` replace the `include` line with:

```json
  "include": ["src", "scripts", "extensions", "evals"]
```

- [ ] **Step 4: Run tests in the new directories**

Replace `pigeon/vitest.config.ts` with:

```ts
import { defineConfig } from "vitest/config";

/** Pigeon's tests live beside its source, extensions, scripts, and evals. */
export default defineConfig({
  test: {
    environment: "node",
    include: [
      "src/**/*.test.ts",
      "scripts/**/*.test.ts",
      "extensions/**/*.test.ts",
      "evals/**/*.test.ts",
    ],
  },
});
```

- [ ] **Step 5: Verify nothing broke**

Run: `pnpm check`
Expected: type-check passes and `Tests  7 passed (7)`.

- [ ] **Step 6: Commit**

```sh
git add package.json pnpm-lock.yaml tsconfig.json vitest.config.ts
git commit -m "chore(pigeon): type-check and test extensions and evals"
```

---

### Task 2: Run a brain command without ever rejecting

**Files:**
- Create: `pigeon/src/brain/runBrain.ts`
- Test: `pigeon/src/brain/runBrain.test.ts`

- [ ] **Step 1: Write the failing test**

`pigeon/src/brain/runBrain.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { createBrainRunner, describeFailure } from "./runBrain.ts";

/** Node stands in for brain: these tests are about capturing a child process. */
const node = (): ReturnType<typeof createBrainRunner> => {
  return createBrainRunner({ cwd: process.cwd(), command: process.execPath });
};

describe("createBrainRunner", () => {
  it("captures trimmed output and a zero exit code", async () => {
    const result = await node()(["-e", "process.stdout.write(' hello \\n')"]);
    expect(result).toEqual({ stdout: "hello", stderr: "", code: 0 });
  });

  it("resolves with the exit code and stderr when the command fails", async () => {
    const result = await node()([
      "-e",
      "process.stderr.write('bad flag'); process.exit(3)",
    ]);
    expect(result).toEqual({ stdout: "", stderr: "bad flag", code: 3 });
  });

  it("reports a missing command instead of throwing", async () => {
    const run = createBrainRunner({
      cwd: process.cwd(),
      command: "definitely-not-a-command-xyz",
    });
    const result = await run([]);
    expect(result.code).toBe(1);
    expect(result.stderr).toContain("ENOENT");
  });
});

describe("describeFailure", () => {
  it("prefers stderr, then stdout, then the exit code", () => {
    expect(describeFailure({ stdout: "out", stderr: "err", code: 2 })).toBe("err");
    expect(describeFailure({ stdout: "out", stderr: "", code: 2 })).toBe("out");
    expect(describeFailure({ stdout: "", stderr: "", code: 2 })).toBe(
      "brain exited with code 2",
    );
  });
});
```

- [ ] **Step 2: Run it and watch it fail**

Run: `pnpm vitest run src/brain/runBrain.test.ts`
Expected: FAIL, cannot find module `./runBrain.ts`.

- [ ] **Step 3: Write the implementation**

`pigeon/src/brain/runBrain.ts`:

```ts
import { execFile } from "node:child_process";

/** What one `brain` invocation produced. */
export type BrainResult = { stdout: string; stderr: string; code: number };

/** Runs `brain` with the given arguments. Resolves even when brain fails. */
export type BrainRunner = (args: readonly string[]) => Promise<BrainResult>;

/** More output than this means the arguments were wrong, not that there is data. */
const MAX_OUTPUT_BYTES = 8 * 1024 * 1024;

/**
 * Builds a runner bound to one directory, normally the workspace root, so
 * brain selects that workspace.
 *
 * @param options The directory to run in, and the command when it is not `brain` on the PATH.
 * @returns The runner.
 */
export function createBrainRunner(options: {
  cwd: string;
  command?: string;
}): BrainRunner {
  const { cwd, command = "brain" } = options;
  return (args) => {
    return new Promise((resolve) => {
      execFile(
        command,
        [...args],
        {
          cwd,
          env: { ...process.env, NO_COLOR: "1" },
          maxBuffer: MAX_OUTPUT_BYTES,
        },
        (error, stdout, stderr) => {
          const code =
            error === null ? 0 : typeof error.code === "number" ? error.code : 1;
          const errorText =
            stderr.trim() === "" && error !== null ? error.message : stderr.trim();
          resolve({ stdout: stdout.trim(), stderr: errorText, code });
        },
      );
    });
  };
}

/**
 * The text to hand the model when brain failed: what brain said, or its exit code.
 *
 * @param result A failed result.
 * @returns One message.
 */
export function describeFailure(result: Readonly<BrainResult>): string {
  if (result.stderr !== "") {
    return result.stderr;
  }
  return result.stdout !== "" ? result.stdout : `brain exited with code ${result.code}`;
}
```

- [ ] **Step 4: Run it and watch it pass**

Run: `pnpm vitest run src/brain/runBrain.test.ts`
Expected: PASS, 4 tests.

- [ ] **Step 5: Commit**

```sh
git add src/brain/runBrain.ts src/brain/runBrain.test.ts
git commit -m "feat(pigeon): run brain commands without rejecting"
```

---

### Task 3: Parse brain's JSON output tolerantly

**Files:**
- Create: `pigeon/src/brain/shapes.ts`
- Test: `pigeon/src/brain/shapes.test.ts`

- [ ] **Step 1: Write the failing test**

`pigeon/src/brain/shapes.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import {
  parseAddReport,
  parseProjectList,
  parseSearchReport,
  parseSetReport,
  parseStats,
} from "./shapes.ts";

const STATS = JSON.stringify({
  workspace: "scratch",
  date: "2026-12-06",
  tasks: {
    open: 6,
    due_today: 1,
    overdue: 1,
    mit: 1,
    waiting: 0,
    backlog: 0,
    types: ["finance", "personal", "work"],
  },
  habits: { due_today: 1, done_today: 0 },
  projects: { open: 2, by_status: { "in-progress": 1, "not-started": 1, done: 1 } },
  notes: { projects: 3, areas: 2, resources: 2, archive: 0, capture: 0 },
  inbox: { capture_items: 0, scratch_lines: 2 },
});

describe("parseStats", () => {
  it("reads a stats report", () => {
    const stats = parseStats(STATS);
    expect(stats?.workspace).toBe("scratch");
    expect(stats?.tasks.types).toEqual(["finance", "personal", "work"]);
    expect(stats?.projects.open).toBe(2);
  });

  it("returns undefined for anything that is not a stats report", () => {
    expect(parseStats("")).toBeUndefined();
    expect(parseStats("not json")).toBeUndefined();
    expect(parseStats('{"workspace":"x"}')).toBeUndefined();
  });
});

describe("parseSearchReport", () => {
  it("reads line hits and path-only hits", () => {
    const report = parseSearchReport(
      JSON.stringify({
        query: "oil change",
        total: 2,
        truncated: false,
        hits: [
          { path: "areas/home/car.md", line: 7, text: "| Oil change |", bucket: "areas" },
          { path: "resources/cars/oil-change/notes.md", line: null, text: null, bucket: "resources" },
        ],
      }),
    );
    expect(report?.hits).toHaveLength(2);
    expect(report?.hits[1]?.line).toBeNull();
  });

  it("returns undefined when hits is missing", () => {
    expect(parseSearchReport('{"query":"x"}')).toBeUndefined();
  });
});

describe("parseProjectList", () => {
  it("reads projects and counts", () => {
    const report = parseProjectList(
      JSON.stringify({
        total: 1,
        open: 1,
        by_status: { "in-progress": 1 },
        projects: [
          { slug: "work__launch-newsletter", title: "Launch the newsletter", status: "in-progress", priority: "p1", due: "none", archived: false },
        ],
      }),
    );
    expect(report?.projects[0]?.slug).toBe("work__launch-newsletter");
    expect(report?.open).toBe(1);
  });
});

describe("parseAddReport", () => {
  it("reads created rows with their resolved due date", () => {
    const report = parseAddReport(
      '{"created":[{"id":"T7","name":"Renew passport","kind":"task","due":"2026-12-11"}]}',
    );
    expect(report?.created).toEqual([
      { id: "T7", name: "Renew passport", kind: "task", due: "2026-12-11" },
    ]);
  });

  it("treats a missing due as no due date, for an older brain", () => {
    const report = parseAddReport('{"created":[{"id":"T7","name":"X","kind":"task"}]}');
    expect(report?.created[0]?.due).toBeNull();
  });
});

describe("parseSetReport", () => {
  it("reads the changed fields and the resulting due date", () => {
    const report = parseSetReport(
      JSON.stringify({
        task_id: "T3",
        task_name: "Draft Q1 budget",
        kind: "task",
        changed: [{ field: "priority", from: "p2", to: "p1" }],
        due: null,
      }),
    );
    expect(report?.changed).toEqual([{ field: "priority", from: "p2", to: "p1" }]);
    expect(report?.due).toBeNull();
  });
});
```

- [ ] **Step 2: Run it and watch it fail**

Run: `pnpm vitest run src/brain/shapes.test.ts`
Expected: FAIL, cannot find module `./shapes.ts`.

- [ ] **Step 3: Write the implementation**

`pigeon/src/brain/shapes.ts`:

```ts
/** `brain stats --json`. */
export type StatsReport = {
  workspace: string;
  date: string;
  tasks: {
    open: number;
    due_today: number;
    overdue: number;
    mit: number;
    waiting: number;
    backlog: number;
    types: string[];
  };
  habits: { due_today: number; done_today: number };
  projects: { open: number; by_status: Record<string, number> };
  inbox: { capture_items: number; scratch_lines: number };
};

/** One hit of `brain search --json`. A null line is a match on the path only. */
export type SearchHit = {
  path: string;
  line: number | null;
  text: string | null;
  bucket: string;
};

/** `brain search --json`. */
export type SearchReport = {
  query: string;
  total: number;
  truncated: boolean;
  hits: SearchHit[];
};

/** One project of `brain project list --json`. */
export type ProjectRow = {
  slug: string;
  title: string;
  status: string;
  priority: string;
  due: string;
  archived: boolean;
};

/** `brain project list --json`. */
export type ProjectListReport = {
  total: number;
  open: number;
  by_status: Record<string, number>;
  projects: ProjectRow[];
};

/** `brain tasks add --json`. */
export type AddReport = {
  created: { id: string; name: string; kind: string; due: string | null }[];
};

/** `brain tasks set --json`. */
export type SetReport = {
  task_id: string;
  task_name: string;
  changed: { field: string; from: string; to: string }[];
  due: string | null;
};

type Json = Record<string, unknown>;

function _object(value: unknown): Json | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Json)
    : undefined;
}

function _parse(text: string): Json | undefined {
  try {
    return _object(JSON.parse(text));
  } catch {
    return undefined;
  }
}

function _number(value: unknown): number {
  return typeof value === "number" ? value : 0;
}

function _string(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function _counts(value: unknown): Record<string, number> {
  const counts: Record<string, number> = {};
  Object.entries(_object(value) ?? {}).forEach(([key, count]) => {
    counts[key] = _number(count);
  });
  return counts;
}

/**
 * Reads a stats report. Returns undefined when the text is not one, so a
 * caller can carry on without facts.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseStats(text: string): StatsReport | undefined {
  const root = _parse(text);
  const tasks = _object(root?.["tasks"]);
  if (root === undefined || tasks === undefined || !Array.isArray(tasks["types"])) {
    return undefined;
  }
  const habits = _object(root["habits"]) ?? {};
  const projects = _object(root["projects"]) ?? {};
  const inbox = _object(root["inbox"]) ?? {};
  return {
    workspace: _string(root["workspace"]),
    date: _string(root["date"]),
    tasks: {
      open: _number(tasks["open"]),
      due_today: _number(tasks["due_today"]),
      overdue: _number(tasks["overdue"]),
      mit: _number(tasks["mit"]),
      waiting: _number(tasks["waiting"]),
      backlog: _number(tasks["backlog"]),
      types: tasks["types"].filter((type): type is string => {
        return typeof type === "string";
      }),
    },
    habits: {
      due_today: _number(habits["due_today"]),
      done_today: _number(habits["done_today"]),
    },
    projects: {
      open: _number(projects["open"]),
      by_status: _counts(projects["by_status"]),
    },
    inbox: {
      capture_items: _number(inbox["capture_items"]),
      scratch_lines: _number(inbox["scratch_lines"]),
    },
  };
}

/**
 * Reads a search report.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseSearchReport(text: string): SearchReport | undefined {
  const root = _parse(text);
  if (root === undefined || !Array.isArray(root["hits"])) {
    return undefined;
  }
  const hits = root["hits"].flatMap((raw): SearchHit[] => {
    const hit = _object(raw);
    if (hit === undefined || typeof hit["path"] !== "string") {
      return [];
    }
    return [
      {
        path: hit["path"],
        line: typeof hit["line"] === "number" ? hit["line"] : null,
        text: typeof hit["text"] === "string" ? hit["text"] : null,
        bucket: _string(hit["bucket"]),
      },
    ];
  });
  return {
    query: _string(root["query"]),
    total: typeof root["total"] === "number" ? root["total"] : hits.length,
    truncated: root["truncated"] === true,
    hits,
  };
}

/**
 * Reads a project list.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseProjectList(text: string): ProjectListReport | undefined {
  const root = _parse(text);
  if (root === undefined || !Array.isArray(root["projects"])) {
    return undefined;
  }
  const projects = root["projects"].flatMap((raw): ProjectRow[] => {
    const project = _object(raw);
    if (project === undefined || typeof project["slug"] !== "string") {
      return [];
    }
    return [
      {
        slug: project["slug"],
        title: _string(project["title"]),
        status: _string(project["status"]),
        priority: _string(project["priority"]),
        due: _string(project["due"]),
        archived: project["archived"] === true,
      },
    ];
  });
  return {
    total: typeof root["total"] === "number" ? root["total"] : projects.length,
    open: _number(root["open"]),
    by_status: _counts(root["by_status"]),
    projects,
  };
}

/**
 * Reads the reply of `tasks add --json`.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseAddReport(text: string): AddReport | undefined {
  const root = _parse(text);
  if (root === undefined || !Array.isArray(root["created"])) {
    return undefined;
  }
  return {
    created: root["created"].flatMap((raw) => {
      const row = _object(raw);
      if (row === undefined || typeof row["id"] !== "string") {
        return [];
      }
      return [
        {
          id: row["id"],
          name: _string(row["name"]),
          kind: _string(row["kind"]),
          due: typeof row["due"] === "string" && row["due"] !== "" ? row["due"] : null,
        },
      ];
    }),
  };
}

/**
 * Reads the reply of `tasks set --json`.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseSetReport(text: string): SetReport | undefined {
  const root = _parse(text);
  if (root === undefined || typeof root["task_id"] !== "string") {
    return undefined;
  }
  const changed = Array.isArray(root["changed"]) ? root["changed"] : [];
  return {
    task_id: root["task_id"],
    task_name: _string(root["task_name"]),
    changed: changed.flatMap((raw) => {
      const change = _object(raw);
      if (change === undefined) {
        return [];
      }
      return [
        {
          field: _string(change["field"]),
          from: _string(change["from"]),
          to: _string(change["to"]),
        },
      ];
    }),
    due: typeof root["due"] === "string" && root["due"] !== "" ? root["due"] : null,
  };
}
```

- [ ] **Step 4: Run it and watch it pass**

Run: `pnpm vitest run src/brain/shapes.test.ts`
Expected: PASS, 8 tests.

- [ ] **Step 5: Commit**

```sh
git add src/brain/shapes.ts src/brain/shapes.test.ts
git commit -m "feat(pigeon): parse brain's JSON reports tolerantly"
```

---

### Task 4: Pigeon's identity, rules, and facts text

**Files:**
- Create: `pigeon/src/tools/names.ts`
- Create: `pigeon/src/prompt/identity.ts`
- Create: `pigeon/src/prompt/facts.ts`
- Test: `pigeon/src/prompt/identity.test.ts`
- Test: `pigeon/src/prompt/facts.test.ts`

- [ ] **Step 1: Write the failing tests**

`pigeon/src/prompt/identity.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { TOOL_NAMES } from "../tools/names.ts";
import { PIGEON_PREAMBLE, PIGEON_RULES } from "./identity.ts";

describe("Pigeon's standing prompt", () => {
  it("says it is an assistant for notes and tasks, not a programmer", () => {
    expect(PIGEON_PREAMBLE).toContain("Pigeon");
    expect(PIGEON_PREAMBLE).toContain("not a programmer");
  });

  it("names every tool, so the rules and the tools cannot drift apart", () => {
    Object.values(TOOL_NAMES).forEach((name) => {
      expect(PIGEON_RULES).toContain(name);
    });
  });

  it("stays small: it is paid for on every model call", () => {
    expect(PIGEON_PREAMBLE.length + PIGEON_RULES.length).toBeLessThan(2600);
  });

  it("tells the model to hand dates to tools instead of computing them", () => {
    expect(PIGEON_RULES).toContain("next friday");
    expect(PIGEON_RULES).toContain("Never work one out yourself");
  });
});
```

`pigeon/src/prompt/facts.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import type { StatsReport } from "../brain/shapes.ts";
import { buildFactsMessage, buildWorkspaceSection, formatClock } from "./facts.ts";

const STATS: StatsReport = {
  workspace: "scratch",
  date: "2026-12-06",
  tasks: { open: 6, due_today: 1, overdue: 1, mit: 1, waiting: 0, backlog: 2, types: ["finance", "work"] },
  habits: { due_today: 1, done_today: 0 },
  projects: { open: 2, by_status: { "in-progress": 1, "not-started": 1, done: 1 } },
  inbox: { capture_items: 0, scratch_lines: 2 },
};

/** A local-time date, so the test does not depend on the machine's timezone. */
const SUNDAY_AFTERNOON = new Date(2026, 11, 6, 16, 58);

describe("formatClock", () => {
  it("spells out the weekday, the date, and the time", () => {
    expect(formatClock(SUNDAY_AFTERNOON)).toBe("Sunday 2026-12-06, 16:58");
  });

  it("pads single digits", () => {
    expect(formatClock(new Date(2027, 0, 4, 9, 5))).toBe("Monday 2027-01-04, 09:05");
  });
});

describe("buildWorkspaceSection", () => {
  it("holds only facts that rarely change", () => {
    const section = buildWorkspaceSection({ stats: STATS });
    expect(section).toContain("Workspace: scratch");
    expect(section).toContain("finance, work");
    expect(section).not.toMatch(/\d{4}-\d{2}-\d{2}/);
    expect(section).not.toContain("open");
  });

  it("says so when no category is in use yet", () => {
    const section = buildWorkspaceSection({
      stats: { ...STATS, tasks: { ...STATS.tasks, types: [] } },
    });
    expect(section).toContain("none yet");
  });

  it("degrades to one line when stats are unavailable", () => {
    expect(buildWorkspaceSection({ stats: undefined })).toBe(
      "Workspace facts are unavailable right now. The tools still work.",
    );
  });
});

describe("buildFactsMessage", () => {
  it("carries the clock and the counts", () => {
    const message = buildFactsMessage({ now: SUNDAY_AFTERNOON, stats: STATS });
    expect(message).toContain("Now: Sunday 2026-12-06, 16:58 local time.");
    expect(message).toContain("Tasks: 6 open, 1 due today, 1 overdue, 1 MIT, 0 waiting, 2 in backlog.");
    expect(message).toContain("Habits: 1 due today, 0 done.");
    expect(message).toContain("Projects: 2 open.");
    expect(message).toContain("In-basket: 0 capture items, 2 scratch lines.");
  });

  it("carries only the clock when stats are unavailable", () => {
    expect(buildFactsMessage({ now: SUNDAY_AFTERNOON, stats: undefined })).toBe(
      "Now: Sunday 2026-12-06, 16:58 local time.",
    );
  });
});
```

- [ ] **Step 2: Run them and watch them fail**

Run: `pnpm vitest run src/prompt`
Expected: FAIL, cannot find modules `../tools/names.ts`, `./identity.ts`, `./facts.ts`.

- [ ] **Step 3: Write the tool names**

`pigeon/src/tools/names.ts`:

```ts
/** Every tool Pigeon registers. The prompt and the tools both read this. */
export const TOOL_NAMES = {
  tasksList: "tasks_list",
  tasksAdd: "tasks_add",
  taskUpdate: "task_update",
  taskComplete: "task_complete",
  taskDefer: "task_defer",
  notesSearch: "notes_search",
  noteAppend: "note_append",
  projectsList: "projects_list",
} as const;
```

- [ ] **Step 4: Write the identity and rules**

`pigeon/src/prompt/identity.ts`:

```ts
import { TOOL_NAMES } from "../tools/names.ts";

/**
 * Who Pigeon is. Replaces pi's "coding assistant" preamble, which also drops
 * pi's coding rules and its pointer to pi's own documentation.
 */
export const PIGEON_PREAMBLE =
  "You are Pigeon, the agent for a person's brain: their notes, kept as " +
  "projects, areas, resources, and an archive, and their task system. You are " +
  "an assistant, not a programmer. Answer from their notes and keep their " +
  "tasks current, quickly and exactly. Never invent a fact, a date, or a " +
  "number: when the notes do not say, say so.";

const T = TOOL_NAMES;

/**
 * What the tool definitions cannot say on their own: which tool answers which
 * kind of request, and when a skill is worth its length. Every line is paid
 * for on every model call, so each one must prevent a real mistake.
 */
export const PIGEON_RULES = [
  `Tasks: use ${T.tasksList}, ${T.tasksAdd}, ${T.taskUpdate}, ${T.taskComplete} and ${T.taskDefer}. Never read or edit the task files, and never run "brain tasks" through bash.`,
  'Give dates to the task tools the way the person said them: "tomorrow", "friday", "next friday", "in 2 weeks", or YYYY-MM-DD. The tool works out the date. Never work one out yourself.',
  `A question about something the person wrote down ("when did I", "how much", "what was"): call ${T.notesSearch} with one to three distinctive words, read the note if the matching line is not enough, then answer with the fact and the note's path.`,
  `To add a line to a note that exists, use ${T.noteAppend}.`,
  `Projects and their counts: ${T.projectsList}.`,
  'The current date, time, and counts arrive with each request. Use them directly for "what day is it" or "how many tasks".',
  "A request to add, complete, or change a task is already permission. Do it, then say what changed in one line with the task id. Ask first only before deleting.",
  "Only say something was done after the tool that did it succeeded.",
  "Never delete or move a note, and never send anything outside this machine, unless the person asked for exactly that in this conversation. Never put a password, key, or other secret in a note or task.",
  "Read a skill only for multi-step work: triage, planning a day, processing the in-basket, filing or moving notes, creating or archiving a project, sync, contacts. Never for a simple task change or a lookup.",
  "The workspace instructions are already in your context. Do not read AGENTS.md again.",
  "Unless the workspace instructions set a response format, answer in one to three plain sentences: no headings, no tables, no preamble.",
]
  .map((rule) => {
    return `- ${rule}`;
  })
  .join("\n");
```

- [ ] **Step 5: Write the facts builders**

`pigeon/src/prompt/facts.ts`:

```ts
import type { StatsReport } from "../brain/shapes.ts";

const WEEKDAYS = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
] as const;

function _pad(value: number): string {
  return String(value).padStart(2, "0");
}

/**
 * The local date and time as the model should read it.
 *
 * @param now The moment to describe.
 * @returns For example `Sunday 2026-12-06, 16:58`.
 */
export function formatClock(now: Date): string {
  const date = `${now.getFullYear()}-${_pad(now.getMonth() + 1)}-${_pad(now.getDate())}`;
  return `${WEEKDAYS[now.getDay()]} ${date}, ${_pad(now.getHours())}:${_pad(now.getMinutes())}`;
}

/**
 * The `<workspace>` section of the system prompt. It holds only facts that
 * rarely change, because a change here makes the model re-read everything
 * after it. Counts and the clock go in the facts message instead.
 *
 * @param options The stats, or undefined when brain could not report them.
 * @returns The section text.
 */
export function buildWorkspaceSection(options: {
  stats: StatsReport | undefined;
}): string {
  const { stats } = options;
  if (stats === undefined) {
    return "Workspace facts are unavailable right now. The tools still work.";
  }
  const types =
    stats.tasks.types.length === 0 ? "none yet" : stats.tasks.types.join(", ");
  return [
    `Workspace: ${stats.workspace}`,
    `Task categories in use: ${types}. Use "unassigned" when none fits.`,
  ].join("\n");
}

/**
 * The hidden message added to each request: everything that changes often.
 * It sits at the end of the conversation, so the cached prompt above it
 * stays valid.
 *
 * @param options The clock, and the stats when brain reported them.
 * @returns The message text.
 */
export function buildFactsMessage(options: {
  now: Date;
  stats: StatsReport | undefined;
}): string {
  const { now, stats } = options;
  const clock = `Now: ${formatClock(now)} local time.`;
  if (stats === undefined) {
    return clock;
  }
  const { tasks, habits, projects, inbox } = stats;
  return [
    clock,
    `Tasks: ${tasks.open} open, ${tasks.due_today} due today, ${tasks.overdue} overdue, ${tasks.mit} MIT, ${tasks.waiting} waiting, ${tasks.backlog} in backlog.`,
    `Habits: ${habits.due_today} due today, ${habits.done_today} done.`,
    `Projects: ${projects.open} open.`,
    `In-basket: ${inbox.capture_items} capture items, ${inbox.scratch_lines} scratch lines.`,
  ].join("\n");
}
```

- [ ] **Step 6: Run them and watch them pass**

Run: `pnpm vitest run src/prompt`
Expected: PASS, 11 tests.

- [ ] **Step 7: Commit**

```sh
git add src/tools/names.ts src/prompt
git commit -m "feat(pigeon): write Pigeon's identity, rules, and facts text"
```

---

### Task 5: Install the prompt, and retire SYSTEM.md

**Files:**
- Create: `pigeon/src/testing/fakePi.ts`
- Create: `pigeon/extensions/prompt.ts`
- Test: `pigeon/extensions/prompt.test.ts`
- Delete: `pigeon/SYSTEM.md`
- Modify: `pigeon/src/main.ts` (the comment only)
- Modify: `docs/pigeon.md`

- [ ] **Step 1: Write the test helper**

`pigeon/src/testing/fakePi.ts`:

```ts
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

type Handler = (event: unknown, ctx: unknown) => unknown;

/** A tool as an extension registered it, loosely typed for tests. */
export type FakeTool = {
  name: string;
  description: string;
  parameters: unknown;
  prepareArguments?: (args: unknown) => unknown;
  execute: (
    toolCallId: string,
    params: unknown,
    signal: undefined,
    onUpdate: undefined,
    ctx: { cwd: string },
  ) => Promise<{ content: { type: string; text: string }[] }>;
};

/** What a fake pi recorded. */
export type FakePi = {
  api: ExtensionAPI;
  tools: FakeTool[];
  emit: (name: string, event: unknown, ctx?: unknown) => Promise<unknown[]>;
};

/**
 * The two parts of pi's extension API that Pigeon's extensions use, recorded
 * so a test can fire an event or call a tool.
 *
 * @returns The fake and what it recorded.
 */
export function createFakePi(): FakePi {
  const handlers = new Map<string, Handler[]>();
  const tools: FakeTool[] = [];
  const api = {
    on: (name: string, handler: Handler): void => {
      handlers.set(name, [...(handlers.get(name) ?? []), handler]);
    },
    registerTool: (tool: FakeTool): void => {
      tools.push(tool);
    },
  } as unknown as ExtensionAPI;
  return {
    api,
    tools,
    emit: async (name, event, ctx = {}) => {
      const results: unknown[] = [];
      for (const handler of handlers.get(name) ?? []) {
        results.push(await handler(event, ctx));
      }
      return results;
    },
  };
}
```

- [ ] **Step 2: Write the failing test**

`pigeon/extensions/prompt.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { PIGEON_PREAMBLE, PIGEON_RULES } from "../src/prompt/identity.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import prompt from "./prompt.ts";

describe("the prompt extension", () => {
  it("replaces pi's preamble, adds the rules, and leaves launch instructions alone", async () => {
    const pi = createFakePi();
    prompt(pi.api);
    const event = {
      systemPromptOptions: {
        customPrompt: undefined as string | undefined,
        sections: {} as Record<string, string>,
        appendSystemPrompt: "actor and channel policy from the launcher",
      },
    };

    await pi.emit("before_agent_start", event);

    expect(event.systemPromptOptions.customPrompt).toBe(PIGEON_PREAMBLE);
    expect(event.systemPromptOptions.sections["rules"]).toBe(PIGEON_RULES);
    expect(event.systemPromptOptions.appendSystemPrompt).toBe(
      "actor and channel policy from the launcher",
    );
  });
});
```

- [ ] **Step 3: Run it and watch it fail**

Run: `pnpm vitest run extensions/prompt.test.ts`
Expected: FAIL, cannot find module `./prompt.ts`.

- [ ] **Step 4: Write the extension**

`pigeon/extensions/prompt.ts`:

```ts
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { PIGEON_PREAMBLE, PIGEON_RULES } from "../src/prompt/identity.ts";

/**
 * Makes pi speak as Pigeon. Setting a custom preamble drops pi's "coding
 * assistant" preamble, its coding rules, and its pointer to pi's own
 * documentation. Whatever the launcher or brain appended (the acting person,
 * the channel, the response policy) is left exactly as it arrived.
 */
export default function prompt(pi: ExtensionAPI): void {
  pi.on("before_agent_start", (event) => {
    event.systemPromptOptions.customPrompt = PIGEON_PREAMBLE;
    event.systemPromptOptions.sections["rules"] = PIGEON_RULES;
  });
}
```

- [ ] **Step 5: Run it and watch it pass**

Run: `pnpm vitest run extensions/prompt.test.ts`
Expected: PASS, 1 test.

- [ ] **Step 6: Delete SYSTEM.md and fix the references to it**

Run: `git rm SYSTEM.md`

In `pigeon/src/main.ts`, replace the comment block above `const packageDir` with:

```ts
/**
 * `pigeon`: Pigeon, brain's own agent harness on pi. Work in progress: see
 * `docs/pigeon.md`.
 *
 * Everything that makes Pigeon different lives in this directory:
 * `src/brand.ts` (how it looks), `extensions/` (its prompt, the facts it is
 * given, its tools, and its guard), `src/` (the logic those extensions call),
 * and `skills/` and `prompts/` when it has any. The launcher in
 * `@avandar/aiviary-core` hands them to pi.
 */
```

In `docs/pigeon.md`, in the "What exists" table, replace the row that starts `| Instructions, appended to pi's system prompt |` with:

```markdown
| Identity and rules, replacing pi's own preamble | `pigeon/src/prompt/identity.ts`, installed by `pigeon/extensions/prompt.ts` |
```

- [ ] **Step 7: Verify the whole package**

Run: `pnpm check`
Expected: type-check passes, all tests pass.

- [ ] **Step 8: Commit**

```sh
git add -A src/testing extensions/prompt.ts extensions/prompt.test.ts src/main.ts ../docs/pigeon.md
git commit -m "feat(pigeon): speak as Pigeon instead of a coding assistant"
```

---

### Task 6: Inject workspace facts

**Files:**
- Create: `pigeon/src/brain/stats.ts`
- Create: `pigeon/extensions/context.ts`
- Test: `pigeon/src/brain/stats.test.ts`
- Test: `pigeon/extensions/context.test.ts`

- [ ] **Step 1: Write the failing tests**

`pigeon/src/brain/stats.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import type { BrainRunner } from "./runBrain.ts";
import { loadStats } from "./stats.ts";

const REPORT =
  '{"workspace":"scratch","date":"2026-12-06","tasks":{"open":6,"due_today":1,"overdue":1,"mit":1,"waiting":0,"backlog":0,"types":["work"]},"habits":{"due_today":0,"done_today":0},"projects":{"open":2,"by_status":{}},"inbox":{"capture_items":0,"scratch_lines":0}}';

describe("loadStats", () => {
  it("asks brain for stats as JSON", async () => {
    const calls: (readonly string[])[] = [];
    const run: BrainRunner = async (args) => {
      calls.push(args);
      return { stdout: REPORT, stderr: "", code: 0 };
    };
    const stats = await loadStats(run);
    expect(calls).toEqual([["stats", "--json"]]);
    expect(stats?.tasks.open).toBe(6);
  });

  it("returns undefined when brain fails, for example an older brain with no stats command", async () => {
    const run: BrainRunner = async () => {
      return { stdout: "", stderr: "unrecognized subcommand 'stats'", code: 2 };
    };
    expect(await loadStats(run)).toBeUndefined();
  });
});
```

`pigeon/extensions/context.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import { createContextExtension } from "./context.ts";

const REPORT =
  '{"workspace":"scratch","date":"2026-12-06","tasks":{"open":6,"due_today":1,"overdue":1,"mit":1,"waiting":0,"backlog":0,"types":["work"]},"habits":{"due_today":0,"done_today":0},"projects":{"open":2,"by_status":{}},"inbox":{"capture_items":0,"scratch_lines":0}}';

function setup(run: BrainRunner) {
  const pi = createFakePi();
  const cwds: string[] = [];
  createContextExtension({
    createRunner: (cwd) => {
      cwds.push(cwd);
      return run;
    },
    now: () => {
      return new Date(2026, 11, 6, 16, 58);
    },
  })(pi.api);
  return { pi, cwds };
}

function userEvent() {
  return {
    messageType: "user",
    systemPromptOptions: { sections: {} as Record<string, string> },
  };
}

describe("the context extension", () => {
  it("puts stable facts in the prompt and volatile facts in a hidden message", async () => {
    const { pi, cwds } = setup(async () => {
      return { stdout: REPORT, stderr: "", code: 0 };
    });
    const event = userEvent();

    const [result] = await pi.emit("before_agent_start", event, { cwd: "/w" });

    expect(cwds).toEqual(["/w"]);
    expect(event.systemPromptOptions.sections["workspace"]).toContain("Workspace: scratch");
    expect(result).toEqual({
      message: {
        customType: "pigeon-facts",
        content: expect.stringContaining("Now: Sunday 2026-12-06, 16:58 local time."),
        display: false,
      },
    });
    expect(JSON.stringify(result)).toContain("Tasks: 6 open");
  });

  it("still sends the clock when brain cannot report stats", async () => {
    const { pi } = setup(async () => {
      return { stdout: "", stderr: "boom", code: 1 };
    });
    const event = userEvent();

    const [result] = await pi.emit("before_agent_start", event, { cwd: "/w" });

    expect(event.systemPromptOptions.sections["workspace"]).toContain("unavailable");
    expect(result).toEqual({
      message: {
        customType: "pigeon-facts",
        content: "Now: Sunday 2026-12-06, 16:58 local time.",
        display: false,
      },
    });
  });

  it("adds no message to a run that an extension message started", async () => {
    const { pi } = setup(async () => {
      return { stdout: REPORT, stderr: "", code: 0 };
    });
    const event = { ...userEvent(), messageType: "custom" };

    const [result] = await pi.emit("before_agent_start", event, { cwd: "/w" });

    expect(result).toBeUndefined();
  });
});
```

- [ ] **Step 2: Run them and watch them fail**

Run: `pnpm vitest run src/brain/stats.test.ts extensions/context.test.ts`
Expected: FAIL, cannot find modules `./stats.ts` and `./context.ts`.

- [ ] **Step 3: Write the loader**

`pigeon/src/brain/stats.ts`:

```ts
import type { BrainRunner } from "./runBrain.ts";
import { parseStats } from "./shapes.ts";
import type { StatsReport } from "./shapes.ts";

/**
 * Asks brain for the workspace snapshot. Undefined means brain could not
 * report it: facts are an optimization, so callers carry on without them.
 *
 * @param run The runner bound to the workspace.
 * @returns The stats, or undefined.
 */
export async function loadStats(run: BrainRunner): Promise<StatsReport | undefined> {
  const result = await run(["stats", "--json"]);
  return result.code === 0 ? parseStats(result.stdout) : undefined;
}
```

- [ ] **Step 4: Write the extension**

`pigeon/extensions/context.ts`:

```ts
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { createBrainRunner } from "../src/brain/runBrain.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { loadStats } from "../src/brain/stats.ts";
import { buildFactsMessage, buildWorkspaceSection } from "../src/prompt/facts.ts";

/** What the context extension needs from the outside world. */
export type ContextDeps = {
  createRunner: (cwd: string) => BrainRunner;
  now: () => Date;
};

/**
 * Tells the model what code already knows, before every request, so it never
 * spends a model call finding out.
 *
 * Facts that rarely change go in the system prompt. Facts that change often
 * go in a hidden message at the end of the conversation, which leaves the
 * cached prompt above it valid.
 *
 * @param deps How to reach brain and the clock.
 * @returns The extension.
 */
export function createContextExtension(deps: ContextDeps) {
  return (pi: ExtensionAPI): void => {
    pi.on("before_agent_start", async (event, ctx) => {
      const stats = await loadStats(deps.createRunner(ctx.cwd));
      event.systemPromptOptions.sections["workspace"] = buildWorkspaceSection({ stats });
      if (event.messageType !== "user") {
        return undefined;
      }
      return {
        message: {
          customType: "pigeon-facts",
          content: buildFactsMessage({ now: deps.now(), stats }),
          display: false,
        },
      };
    });
  };
}

export default createContextExtension({
  createRunner: (cwd) => {
    return createBrainRunner({ cwd });
  },
  now: () => {
    return new Date();
  },
});
```

- [ ] **Step 5: Run them and watch them pass**

Run: `pnpm vitest run src/brain/stats.test.ts extensions/context.test.ts`
Expected: PASS, 5 tests.

- [ ] **Step 6: Commit**

```sh
git add src/brain/stats.ts src/brain/stats.test.ts extensions/context.ts extensions/context.test.ts
git commit -m "feat(pigeon): inject workspace facts before each request"
```

---

### Task 7: Argument normalizers and result formatters

**Files:**
- Create: `pigeon/src/tools/normalize.ts`
- Create: `pigeon/src/tools/format.ts`
- Create: `pigeon/src/tools/result.ts`
- Create: `pigeon/src/tools/stringEnum.ts`
- Test: `pigeon/src/tools/normalize.test.ts`
- Test: `pigeon/src/tools/format.test.ts`
- Test: `pigeon/src/tools/stringEnum.test.ts`

- [ ] **Step 1: Write the failing tests**

`pigeon/src/tools/normalize.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { normalizeFields, normalizePriority, normalizeStatus } from "./normalize.ts";

describe("normalizePriority", () => {
  it("accepts the spellings a small model produces", () => {
    expect(normalizePriority("P2")).toBe("p2");
    expect(normalizePriority(" p 1 ")).toBe("p1");
    expect(normalizePriority("3")).toBe("p3");
  });

  it("leaves anything else for the schema to reject", () => {
    expect(normalizePriority("urgent")).toBe("urgent");
    expect(normalizePriority(2)).toBe(2);
    expect(normalizePriority(undefined)).toBeUndefined();
  });
});

describe("normalizeStatus", () => {
  it("lower-cases and joins words with underscores", () => {
    expect(normalizeStatus("In Progress")).toBe("in_progress");
    expect(normalizeStatus("not-started")).toBe("not_started");
    expect(normalizeStatus(7)).toBe(7);
  });
});

describe("normalizeFields", () => {
  it("applies each normalizer to its field and keeps the rest", () => {
    expect(
      normalizeFields({ priority: "P1", name: "Call" }, { priority: normalizePriority }),
    ).toEqual({ priority: "p1", name: "Call" });
  });

  it("passes non-objects through for the schema to reject", () => {
    expect(normalizeFields("nope", { priority: normalizePriority })).toBe("nope");
  });
});
```

`pigeon/src/tools/format.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { capLines, compactListing, formatDue } from "./format.ts";

describe("compactListing", () => {
  it("drops blank lines and trailing spaces", () => {
    expect(compactListing("== Today ==  \n\n[T1] P1 Call  \n        not started\n")).toEqual([
      "== Today ==",
      "[T1] P1 Call",
      "        not started",
    ]);
  });
});

describe("capLines", () => {
  it("returns everything when it fits", () => {
    expect(capLines({ lines: ["a", "b"], max: 2, hint: "Narrow it." })).toBe("a\nb");
  });

  it("cuts and says how much was cut and what to do", () => {
    expect(capLines({ lines: ["a", "b", "c", "d"], max: 2, hint: "Narrow it." })).toBe(
      "a\nb\n(2 more lines not shown. Narrow it.)",
    );
  });
});

describe("formatDue", () => {
  it("adds the weekday so a wrong date is visible", () => {
    expect(formatDue("2026-12-11")).toBe("due Fri 2026-12-11");
  });

  it("says when there is no due date", () => {
    expect(formatDue(null)).toBe("no due date");
  });

  it("echoes anything that is not a date as it is", () => {
    expect(formatDue("someday")).toBe("due someday");
  });
});
```


`pigeon/src/tools/stringEnum.test.ts`:

```ts
import { Type } from "typebox";
import type { Static } from "typebox";
import { describe, expect, it } from "vitest";
import { stringEnum } from "./stringEnum.ts";

describe("stringEnum", () => {
  it("emits a plain string enum with its description", () => {
    expect(stringEnum(["p0", "p1"], { description: "Priority." })).toEqual({
      type: "string",
      enum: ["p0", "p1"],
      description: "Priority.",
    });
  });

  it("types an optional field as the union of its values", () => {
    const schema = Type.Object({ view: Type.Optional(stringEnum(["today", "all"])) });
    const empty: Static<typeof schema> = {};
    const today: Static<typeof schema> = { view: "today" };
    expect([empty, today]).toEqual([{}, { view: "today" }]);
  });
});
```

- [ ] **Step 2: Run them and watch them fail**

Run: `pnpm vitest run src/tools/normalize.test.ts src/tools/format.test.ts src/tools/stringEnum.test.ts`
Expected: FAIL, cannot find modules `./normalize.ts`, `./format.ts`, and `./stringEnum.ts`.

- [ ] **Step 3: Write the normalizers**

`pigeon/src/tools/normalize.ts`:

```ts
/**
 * Accepts `P2`, `p 2`, and `2` as `p2`. Small models vary the spelling, and a
 * rejected argument costs a whole extra model call.
 *
 * @param value The raw argument.
 * @returns The normalized priority, or the value untouched when it is not a string.
 */
export function normalizePriority(value: unknown): unknown {
  if (typeof value !== "string") {
    return value;
  }
  const compact = value.trim().toLowerCase().replace(/\s+/g, "");
  return /^[0-4]$/.test(compact) ? `p${compact}` : compact;
}

/**
 * Accepts `In Progress` and `not-started` as `in_progress` and `not_started`.
 *
 * @param value The raw argument.
 * @returns The normalized status, or the value untouched when it is not a string.
 */
export function normalizeStatus(value: unknown): unknown {
  if (typeof value !== "string") {
    return value;
  }
  return value.trim().toLowerCase().replace(/[\s-]+/g, "_");
}

/**
 * Applies a normalizer to each named field of an arguments object.
 *
 * @param args The raw tool arguments.
 * @param normalizers A normalizer per field name.
 * @returns A new object, or the input untouched when it is not an object.
 */
export function normalizeFields(
  args: unknown,
  normalizers: Readonly<Record<string, (value: unknown) => unknown>>,
): unknown {
  if (typeof args !== "object" || args === null || Array.isArray(args)) {
    return args;
  }
  const normalized: Record<string, unknown> = { ...(args as Record<string, unknown>) };
  Object.entries(normalizers).forEach(([field, normalize]) => {
    if (field in normalized) {
      normalized[field] = normalize(normalized[field]);
    }
  });
  return normalized;
}
```

- [ ] **Step 4: Write the formatters and the result envelope**

`pigeon/src/tools/format.ts`:

```ts
const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] as const;

/**
 * A brain listing with its blank lines and trailing spaces removed.
 *
 * @param text brain's plain output.
 * @returns The lines worth sending to the model.
 */
export function compactListing(text: string): string[] {
  return text
    .split("\n")
    .map((line) => {
      return line.trimEnd();
    })
    .filter((line) => {
      return line !== "";
    });
}

/**
 * Joins lines, cutting at a maximum and saying what was cut and what to do.
 *
 * @param options The lines, the maximum, and the advice when cut.
 * @returns The text for the model.
 */
export function capLines(options: {
  lines: readonly string[];
  max: number;
  hint: string;
}): string {
  const { lines, max, hint } = options;
  if (lines.length <= max) {
    return lines.join("\n");
  }
  const cut = lines.length - max;
  return [...lines.slice(0, max), `(${cut} more lines not shown. ${hint})`].join("\n");
}

/**
 * A due date with its weekday, so a date that landed on the wrong day is
 * visible to the model and to the person.
 *
 * @param due `YYYY-MM-DD`, or null for no due date.
 * @returns For example `due Fri 2026-12-11`.
 */
export function formatDue(due: string | null): string {
  if (due === null) {
    return "no due date";
  }
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(due);
  if (match === null) {
    return `due ${due}`;
  }
  const day = new Date(
    Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])),
  ).getUTCDay();
  return `due ${WEEKDAYS[day]} ${due}`;
}
```

`pigeon/src/tools/result.ts`:

```ts
/** What every Pigeon tool returns: text for the model and nothing else. */
export type TextResult = {
  content: { type: "text"; text: string }[];
  details: undefined;
};

/**
 * Wraps text as a tool result.
 *
 * @param text What the model should read.
 * @returns The result.
 */
export function textResult(text: string): TextResult {
  return { content: [{ type: "text", text }], details: undefined };
}
```


`pigeon/src/tools/stringEnum.ts`:

```ts
import { Type } from "typebox";
import type { TUnsafe } from "typebox";

/**
 * A string that must be one of a fixed list, as the plain
 * `{ type: "string", enum: [...] }` schema every model provider accepts.
 * TypeBox's own union of literals becomes `anyOf`, which some providers and
 * small models handle badly. pi's `StringEnum` emits the same schema, but its
 * type does not combine with TypeBox's `Static`, so optional enum fields
 * would be typed as required and unknown.
 *
 * @param values The allowed strings.
 * @param options An optional description for the model.
 * @returns The schema, typed as the union of the values.
 */
export function stringEnum<const Values extends readonly string[]>(
  values: Values,
  options: { description?: string } = {},
): TUnsafe<Values[number]> {
  return Type.Unsafe<Values[number]>({ type: "string", enum: [...values], ...options });
}
```

- [ ] **Step 5: Run them and watch them pass**

Run: `pnpm vitest run src/tools/normalize.test.ts src/tools/format.test.ts src/tools/stringEnum.test.ts && pnpm type-check`
Expected: PASS, 13 tests, and no type errors.

- [ ] **Step 6: Commit**

```sh
git add src/tools/normalize.ts src/tools/normalize.test.ts src/tools/format.ts src/tools/format.test.ts src/tools/result.ts src/tools/stringEnum.ts src/tools/stringEnum.test.ts
git commit -m "feat(pigeon): add forgiving argument normalizers and result formatters"
```

---

### Task 8: Task tool logic

**Files:**
- Create: `pigeon/src/tools/tasks.ts`
- Test: `pigeon/src/tools/tasks.test.ts`

- [ ] **Step 1: Write the failing test**

`pigeon/src/tools/tasks.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import type { BrainResult, BrainRunner } from "../brain/runBrain.ts";
import {
  addTasks,
  completeTasks,
  deferTask,
  listTasks,
  prepareAddArguments,
  prepareUpdateArguments,
  updateTask,
} from "./tasks.ts";

/** A runner that records its calls and answers from a queue. */
function fakeRunner(replies: Partial<BrainResult>[]) {
  const calls: string[][] = [];
  const run: BrainRunner = async (args) => {
    calls.push([...args]);
    const reply = replies.shift() ?? {};
    return { stdout: "", stderr: "", code: 0, ...reply };
  };
  return { run, calls };
}

describe("listTasks", () => {
  it("asks for a view as plain text and compacts it", async () => {
    const { run, calls } = fakeRunner([
      { stdout: "== Today ==\n   1 shown / 6 total\n\n[T1] P1 Call the dentist  -- TODAY\n        not started\n" },
    ]);
    const text = await listTasks(run, { view: "today" });
    expect(calls).toEqual([["tasks", "today", "--no-tui"]]);
    expect(text).toBe(
      "== Today ==\n   1 shown / 6 total\n[T1] P1 Call the dentist  -- TODAY\n        not started",
    );
  });

  it("defaults to every open task and passes a search through", async () => {
    const { run, calls } = fakeRunner([{ stdout: "(no tasks match)" }]);
    await listTasks(run, { search: " dentist " });
    expect(calls).toEqual([["tasks", "all", "--no-tui", "--search=dentist"]]);
  });

  it("throws brain's own message when the listing fails", async () => {
    const { run } = fakeRunner([{ code: 2, stderr: "unknown view" }]);
    await expect(listTasks(run, {})).rejects.toThrow("unknown view");
  });
});

describe("addTasks", () => {
  it("adds each task with the date phrase passed through, and echoes the resolved weekday", async () => {
    const { run, calls } = fakeRunner([
      { stdout: '{"created":[{"id":"T7","name":"Renew passport","kind":"task","due":"2026-12-11"}]}' },
    ]);
    const text = await addTasks(run, {
      tasks: [{ name: "Renew passport", priority: "p2", due: "next friday" }],
    });
    expect(calls).toEqual([
      ["tasks", "add", "--name=Renew passport", "--priority=p2", "--type=unassigned", "--json", "--due=next friday"],
    ]);
    expect(text).toBe("Added T7 Renew passport · p2 · due Fri 2026-12-11");
  });

  it("carries every optional field", async () => {
    const { run, calls } = fakeRunner([
      { stdout: '{"created":[{"id":"T8","name":"Send invoice","kind":"task","due":null}]}' },
    ]);
    await addTasks(run, {
      tasks: [
        {
          name: "Send invoice",
          priority: "p1",
          type: "work",
          mit: true,
          hard_deadline: true,
          duration_minutes: 30,
          notes: "-- attach the PDF",
          project: "work__launch-newsletter",
        },
      ],
    });
    expect(calls[0]).toEqual([
      "tasks", "add", "--name=Send invoice", "--priority=p1", "--type=work|mit", "--json",
      "--hard-deadline", "--duration=30", "--notes=-- attach the PDF", "--project=work__launch-newsletter",
    ]);
  });

  it("says which tasks were already added when a later one fails, so a retry does not duplicate them", async () => {
    const { run } = fakeRunner([
      { stdout: '{"created":[{"id":"T7","name":"Buy Dune","kind":"task","due":null}]}' },
      { code: 1, stderr: "invalid --due 'smarch 3'" },
    ]);
    await expect(
      addTasks(run, {
        tasks: [
          { name: "Buy Dune", priority: "p3" },
          { name: "Buy Neuromancer", priority: "p3", due: "smarch 3" },
        ],
      }),
    ).rejects.toThrow(
      'Could not add "Buy Neuromancer": invalid --due \'smarch 3\'. Already added, do not add again: T7 Buy Dune.',
    );
  });
});

describe("updateTask", () => {
  it("sends only the fields given and reports what changed", async () => {
    const { run, calls } = fakeRunner([
      {
        stdout:
          '{"task_id":"T3","task_name":"Draft Q1 budget","kind":"task","changed":[{"field":"due_date","from":"2026-12-07","to":"2026-12-09"}],"due":"2026-12-09"}',
      },
    ]);
    const text = await updateTask(run, { id: "t3", due: "wednesday" });
    expect(calls).toEqual([["tasks", "set", "t3", "--json", "--due=wednesday"]]);
    expect(text).toBe(
      "Updated T3 Draft Q1 budget: due_date 2026-12-07 -> 2026-12-09. Now due Wed 2026-12-09.",
    );
  });

  it("clears the due date with an empty string", async () => {
    const { run, calls } = fakeRunner([
      { stdout: '{"task_id":"T3","task_name":"X","kind":"task","changed":[{"field":"due_date","from":"2026-12-07","to":""}],"due":null}' },
    ]);
    const text = await updateTask(run, { id: "T3", due: "" });
    expect(calls[0]).toEqual(["tasks", "set", "T3", "--json", "--due="]);
    expect(text).toBe("Updated T3 X: due_date 2026-12-07 -> (empty). Now no due date.");
  });

  it("refuses a call that changes nothing, before running brain", async () => {
    const { run, calls } = fakeRunner([]);
    await expect(updateTask(run, { id: "T3" })).rejects.toThrow(
      "Give at least one field to change",
    );
    expect(calls).toEqual([]);
  });
});

describe("completeTasks", () => {
  it("completes each id and reports brain's confirmation", async () => {
    const { run, calls } = fakeRunner([{ stdout: "Completed T1 Call the dentist" }, { stdout: "" }]);
    const text = await completeTasks(run, { ids: ["T1", " h3 "] });
    expect(calls).toEqual([
      ["tasks", "complete", "T1"],
      ["tasks", "complete", "h3"],
    ]);
    expect(text).toBe("Completed T1 Call the dentist\nCompleted h3");
  });

  it("says what was already completed when one fails", async () => {
    const { run } = fakeRunner([{ stdout: "Completed T1" }, { code: 1, stderr: "no task T99" }]);
    await expect(completeTasks(run, { ids: ["T1", "T99"] })).rejects.toThrow(
      "Could not complete T99: no task T99. Already completed: T1.",
    );
  });
});

describe("deferTask", () => {
  it("passes the target through for brain to resolve", async () => {
    const { run, calls } = fakeRunner([{ stdout: "Deferred T3 to 2026-12-09\ndefer_count 0 -> 1" }]);
    const text = await deferTask(run, { id: "T3", to: "next wednesday" });
    expect(calls).toEqual([["tasks", "defer", "T3", "next wednesday"]]);
    expect(text).toBe("Deferred T3 to 2026-12-09\ndefer_count 0 -> 1");
  });
});

describe("argument preparation", () => {
  it("normalizes the priority of every new task", () => {
    expect(
      prepareAddArguments({ tasks: [{ name: "A", priority: "P3" }, { name: "B", priority: "1" }] }),
    ).toEqual({ tasks: [{ name: "A", priority: "p3" }, { name: "B", priority: "p1" }] });
  });

  it("wraps a single task object the model sent without the array", () => {
    expect(prepareAddArguments({ name: "A", priority: "P2" })).toEqual({
      tasks: [{ name: "A", priority: "p2" }],
    });
  });

  it("normalizes priority and status on an update", () => {
    expect(prepareUpdateArguments({ id: "T1", priority: "P0", status: "In Progress" })).toEqual({
      id: "T1",
      priority: "p0",
      status: "in_progress",
    });
  });
});
```

- [ ] **Step 2: Run it and watch it fail**

Run: `pnpm vitest run src/tools/tasks.test.ts`
Expected: FAIL, cannot find module `./tasks.ts`.

- [ ] **Step 3: Write the implementation**

`pigeon/src/tools/tasks.ts`:

```ts
import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure } from "../brain/runBrain.ts";
import type { BrainRunner } from "../brain/runBrain.ts";
import { parseAddReport, parseSetReport } from "../brain/shapes.ts";
import { capLines, compactListing, formatDue } from "./format.ts";
import { normalizeFields, normalizePriority, normalizeStatus } from "./normalize.ts";
import { stringEnum } from "./stringEnum.ts";

const PRIORITIES = ["p0", "p1", "p2", "p3", "p4"] as const;
const VIEWS = ["today", "past_due", "week", "mit", "all", "backlog", "habits"] as const;
const STATUSES = ["not_started", "in_progress", "waiting", "backlog"] as const;

/** A task listing longer than this is cut, with advice to narrow it. */
const MAX_LIST_LINES = 60;

const DATE_HELP =
  'The date as the person said it: "tomorrow", "friday", "next friday", "in 2 weeks", or YYYY-MM-DD.';

export const listTasksSchema = Type.Object({
  view: Type.Optional(
    stringEnum(VIEWS, {
      description:
        "today is due today plus overdue. Default: all open tasks.",
    }),
  ),
  search: Type.Optional(
    Type.String({ description: "Words to match in task names and notes." }),
  ),
});
export type ListTasksParams = Static<typeof listTasksSchema>;

const newTaskSchema = Type.Object({
  name: Type.String({ description: "A short title that still makes sense in a month." }),
  priority: stringEnum(PRIORITIES, {
    description: "p0 urgent, p2 normal, p4 someday. Use p2 when the person gave none.",
  }),
  due: Type.Optional(Type.String({ description: `${DATE_HELP} Leave out for no due date.` })),
  type: Type.Optional(
    Type.String({
      description:
        "One task category from <workspace>, only when the request names or clearly implies it. Leave out otherwise.",
    }),
  ),
  mit: Type.Optional(Type.Boolean({ description: "True when the person calls it a MIT." })),
  hard_deadline: Type.Optional(Type.Boolean()),
  duration_minutes: Type.Optional(Type.Number()),
  notes: Type.Optional(Type.String()),
  project: Type.Optional(Type.String({ description: "A project slug." })),
});
export type NewTask = Static<typeof newTaskSchema>;

export const addTasksSchema = Type.Object({
  tasks: Type.Array(newTaskSchema, { minItems: 1 }),
});
export type AddTasksParams = Static<typeof addTasksSchema>;

export const updateTaskSchema = Type.Object({
  id: Type.String({ description: "A task id such as T12, or a unique part of its name." }),
  name: Type.Optional(Type.String()),
  due: Type.Optional(Type.String({ description: `${DATE_HELP} An empty string clears it.` })),
  priority: Type.Optional(stringEnum(PRIORITIES)),
  status: Type.Optional(stringEnum(STATUSES)),
  notes: Type.Optional(Type.String({ description: "Replaces the notes." })),
  project: Type.Optional(Type.String({ description: "A project slug. Empty unlinks." })),
  duration_minutes: Type.Optional(Type.Number()),
});
export type UpdateTaskParams = Static<typeof updateTaskSchema>;

export const completeTasksSchema = Type.Object({
  ids: Type.Array(Type.String(), { minItems: 1, description: "Task ids such as T12. Habits use H ids." }),
});
export type CompleteTasksParams = Static<typeof completeTasksSchema>;

export const deferTaskSchema = Type.Object({
  id: Type.String({ description: "A task id such as T12, or a unique part of its name." }),
  to: Type.String({
    description: `${DATE_HELP} Or +Nd for N days after its current due date.`,
  }),
});
export type DeferTaskParams = Static<typeof deferTaskSchema>;

/**
 * Lists tasks as brain prints them, compacted.
 *
 * @param run The runner bound to the workspace.
 * @param params The view and search words.
 * @returns The listing for the model.
 */
export async function listTasks(run: BrainRunner, params: ListTasksParams): Promise<string> {
  const args = ["tasks", params.view ?? "all", "--no-tui"];
  const search = params.search?.trim() ?? "";
  if (search !== "") {
    args.push(`--search=${search}`);
  }
  const result = await run(args);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  return capLines({
    lines: compactListing(result.stdout),
    max: MAX_LIST_LINES,
    hint: "Narrow it with view or search.",
  });
}

function _addArgs(task: Readonly<NewTask>): string[] {
  const type = task.type?.trim() ?? "";
  const types = [type === "" ? "unassigned" : type, ...(task.mit === true ? ["mit"] : [])];
  const args = [
    "tasks",
    "add",
    `--name=${task.name}`,
    `--priority=${task.priority}`,
    `--type=${types.join("|")}`,
    "--json",
  ];
  const due = task.due?.trim() ?? "";
  if (due !== "") {
    args.push(`--due=${due}`);
  }
  if (task.hard_deadline === true) {
    args.push("--hard-deadline");
  }
  if (task.duration_minutes !== undefined) {
    args.push(`--duration=${task.duration_minutes}`);
  }
  if (task.notes !== undefined && task.notes !== "") {
    args.push(`--notes=${task.notes}`);
  }
  if (task.project !== undefined && task.project !== "") {
    args.push(`--project=${task.project}`);
  }
  return args;
}

/**
 * Adds tasks one at a time. When one fails, the error names the tasks already
 * added, so the model does not add them again on its retry.
 *
 * @param run The runner bound to the workspace.
 * @param params The tasks to add.
 * @returns One line per task added.
 */
export async function addTasks(run: BrainRunner, params: AddTasksParams): Promise<string> {
  const lines: string[] = [];
  const added: string[] = [];
  for (const task of params.tasks) {
    const result = await run(_addArgs(task));
    const report = result.code === 0 ? parseAddReport(result.stdout) : undefined;
    if (report === undefined) {
      const done =
        added.length === 0 ? "" : ` Already added, do not add again: ${added.join(", ")}.`;
      throw new Error(`Could not add "${task.name}": ${describeFailure(result)}.${done}`);
    }
    report.created.forEach((created) => {
      added.push(`${created.id} ${created.name}`);
      lines.push(
        `Added ${created.id} ${created.name} · ${task.priority} · ${formatDue(created.due)}`,
      );
    });
  }
  return lines.join("\n");
}

function _setArgs(params: Readonly<UpdateTaskParams>): string[] {
  const args: string[] = [];
  if (params.name !== undefined) {
    args.push(`--name=${params.name}`);
  }
  if (params.due !== undefined) {
    args.push(`--due=${params.due.trim()}`);
  }
  if (params.priority !== undefined) {
    args.push(`--priority=${params.priority}`);
  }
  if (params.status !== undefined) {
    args.push(`--status=${params.status}`);
  }
  if (params.notes !== undefined) {
    args.push(`--notes=${params.notes}`);
  }
  if (params.project !== undefined) {
    args.push(`--project=${params.project}`);
  }
  if (params.duration_minutes !== undefined) {
    args.push(`--duration=${params.duration_minutes}`);
  }
  return args;
}

/**
 * Changes fields of one task and reports each field that moved.
 *
 * @param run The runner bound to the workspace.
 * @param params The task and the new values.
 * @returns What changed.
 */
export async function updateTask(run: BrainRunner, params: UpdateTaskParams): Promise<string> {
  const fields = _setArgs(params);
  if (fields.length === 0) {
    throw new Error(
      "Give at least one field to change: name, due, priority, status, notes, project, or duration_minutes.",
    );
  }
  const result = await run(["tasks", "set", params.id.trim(), "--json", ...fields]);
  const report = result.code === 0 ? parseSetReport(result.stdout) : undefined;
  if (report === undefined) {
    throw new Error(describeFailure(result));
  }
  const changes =
    report.changed.length === 0
      ? "nothing changed"
      : report.changed
          .map((change) => {
            return `${change.field} ${change.from === "" ? "(empty)" : change.from} -> ${change.to === "" ? "(empty)" : change.to}`;
          })
          .join(", ");
  return `Updated ${report.task_id} ${report.task_name}: ${changes}. Now ${formatDue(report.due)}.`;
}

/**
 * Marks tasks or habits done, one at a time.
 *
 * @param run The runner bound to the workspace.
 * @param params The ids.
 * @returns One confirmation line per id.
 */
export async function completeTasks(
  run: BrainRunner,
  params: CompleteTasksParams,
): Promise<string> {
  const lines: string[] = [];
  const done: string[] = [];
  for (const raw of params.ids) {
    const id = raw.trim();
    const result = await run(["tasks", "complete", id]);
    if (result.code !== 0) {
      const already = done.length === 0 ? "" : ` Already completed: ${done.join(", ")}.`;
      throw new Error(`Could not complete ${id}: ${describeFailure(result)}.${already}`);
    }
    done.push(id);
    lines.push(compactListing(result.stdout)[0] ?? `Completed ${id}`);
  }
  return lines.join("\n");
}

/**
 * Pushes a task's due date later. brain resolves the target and applies its
 * own defer rules.
 *
 * @param run The runner bound to the workspace.
 * @param params The task and where to move it.
 * @returns brain's report.
 */
export async function deferTask(run: BrainRunner, params: DeferTaskParams): Promise<string> {
  const id = params.id.trim();
  const to = params.to.trim();
  const result = await run(["tasks", "defer", id, to]);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  const lines = compactListing(result.stdout);
  return lines.length === 0 ? `Deferred ${id} to ${to}` : lines.join("\n");
}

/**
 * Forgives the two mistakes small models make with `tasks_add`: an upper-case
 * priority, and a single task sent without its array.
 *
 * @param args The raw tool arguments.
 * @returns Arguments for the schema to validate.
 */
export function prepareAddArguments(args: unknown): unknown {
  if (typeof args !== "object" || args === null || Array.isArray(args)) {
    return args;
  }
  const record = args as Record<string, unknown>;
  const tasks = Array.isArray(record["tasks"])
    ? record["tasks"]
    : "name" in record
      ? [record]
      : undefined;
  if (tasks === undefined) {
    return args;
  }
  return {
    tasks: tasks.map((task) => {
      return normalizeFields(task, { priority: normalizePriority });
    }),
  };
}

/**
 * Forgives upper-case and spaced spellings on `task_update`.
 *
 * @param args The raw tool arguments.
 * @returns Arguments for the schema to validate.
 */
export function prepareUpdateArguments(args: unknown): unknown {
  return normalizeFields(args, { priority: normalizePriority, status: normalizeStatus });
}
```

- [ ] **Step 4: Run it and watch it pass**

Run: `pnpm vitest run src/tools/tasks.test.ts`
Expected: PASS, 15 tests.

- [ ] **Step 5: Type-check**

Run: `pnpm type-check`
Expected: no errors.

- [ ] **Step 6: Commit**

```sh
git add src/tools/tasks.ts src/tools/tasks.test.ts
git commit -m "feat(pigeon): add the task tools' logic over brain commands"
```

---

### Task 9: Register the task tools

**Files:**
- Create: `pigeon/extensions/tasks.ts`
- Test: `pigeon/extensions/tasks.test.ts`

- [ ] **Step 1: Write the failing test**

`pigeon/extensions/tasks.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import type { FakeTool } from "../src/testing/fakePi.ts";
import { createTasksExtension } from "./tasks.ts";

function setup(stdout: string) {
  const pi = createFakePi();
  const calls: string[][] = [];
  const cwds: string[] = [];
  const run: BrainRunner = async (args) => {
    calls.push([...args]);
    return { stdout, stderr: "", code: 0 };
  };
  createTasksExtension({
    createRunner: (cwd) => {
      cwds.push(cwd);
      return run;
    },
  })(pi.api);
  const tool = (name: string): FakeTool => {
    const found = pi.tools.find((candidate) => {
      return candidate.name === name;
    });
    if (found === undefined) {
      throw new Error(`no tool named ${name}`);
    }
    return found;
  };
  return { pi, calls, cwds, tool };
}

describe("the tasks extension", () => {
  it("registers the five task tools", () => {
    const { pi } = setup("");
    expect(
      pi.tools.map((tool) => {
        return tool.name;
      }),
    ).toEqual(["tasks_list", "tasks_add", "task_update", "task_complete", "task_defer"]);
  });

  it("runs brain in the session's directory and returns text for the model", async () => {
    const { tool, calls, cwds } = setup("[T1] P1 Call the dentist");
    const result = await tool("tasks_list").execute("call-1", { view: "today" }, undefined, undefined, {
      cwd: "/workspace",
    });
    expect(cwds).toEqual(["/workspace"]);
    expect(calls).toEqual([["tasks", "today", "--no-tui"]]);
    expect(result.content).toEqual([{ type: "text", text: "[T1] P1 Call the dentist" }]);
  });

  it("normalizes loose arguments before the schema sees them", () => {
    const { tool } = setup("");
    expect(tool("tasks_add").prepareArguments?.({ name: "A", priority: "P2" })).toEqual({
      tasks: [{ name: "A", priority: "p2" }],
    });
    expect(tool("task_update").prepareArguments?.({ id: "T1", priority: "P0" })).toEqual({
      id: "T1",
      priority: "p0",
    });
  });
});
```

- [ ] **Step 2: Run it and watch it fail**

Run: `pnpm vitest run extensions/tasks.test.ts`
Expected: FAIL, cannot find module `./tasks.ts`.

- [ ] **Step 3: Write the extension**

`pigeon/extensions/tasks.ts`:

```ts
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { createBrainRunner } from "../src/brain/runBrain.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import { textResult } from "../src/tools/result.ts";
import {
  addTasks,
  addTasksSchema,
  completeTasks,
  completeTasksSchema,
  deferTask,
  deferTaskSchema,
  listTasks,
  listTasksSchema,
  prepareAddArguments,
  prepareUpdateArguments,
  updateTask,
  updateTaskSchema,
} from "../src/tools/tasks.ts";
import type { AddTasksParams, UpdateTaskParams } from "../src/tools/tasks.ts";

/** What the tasks extension needs from the outside world. */
export type TasksDeps = { createRunner: (cwd: string) => BrainRunner };

/**
 * The task tools. Each one is a typed front for a single `brain tasks`
 * command, so the model never needs the command's syntax or the task file.
 *
 * @param deps How to reach brain.
 * @returns The extension.
 */
export function createTasksExtension(deps: TasksDeps) {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: TOOL_NAMES.tasksList,
      label: "List tasks",
      description:
        "List tasks. Each task starts with its id in brackets, then priority, categories, name, and due date.",
      parameters: listTasksSchema,
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await listTasks(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.tasksAdd,
      label: "Add tasks",
      description:
        "Add one or more tasks in a single call. Returns each new task's id and the date it landed on.",
      parameters: addTasksSchema,
      executionMode: "sequential",
      prepareArguments: (args) => {
        return prepareAddArguments(args) as AddTasksParams;
      },
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await addTasks(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.taskUpdate,
      label: "Update a task",
      description:
        "Change fields of one task: name, due, priority, status, notes, project, or duration. Changing the due date here carries no defer penalty.",
      parameters: updateTaskSchema,
      executionMode: "sequential",
      prepareArguments: (args) => {
        return prepareUpdateArguments(args) as UpdateTaskParams;
      },
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await updateTask(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.taskComplete,
      label: "Complete tasks",
      description:
        "Mark one or more tasks or habits done by id. Look the id up with tasks_list first when you only have a name.",
      parameters: completeTasksSchema,
      executionMode: "sequential",
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await completeTasks(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.taskDefer,
      label: "Defer a task",
      description:
        "Push a task's due date later because it slipped. brain may apply a defer penalty and reports it. For a plain correction of the date, use task_update.",
      parameters: deferTaskSchema,
      executionMode: "sequential",
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await deferTask(deps.createRunner(ctx.cwd), params));
      },
    });
  };
}

export default createTasksExtension({
  createRunner: (cwd) => {
    return createBrainRunner({ cwd });
  },
});
```

- [ ] **Step 4: Run it and watch it pass**

Run: `pnpm vitest run extensions/tasks.test.ts && pnpm type-check`
Expected: PASS, 3 tests, and no type errors.

- [ ] **Step 5: Commit**

```sh
git add extensions/tasks.ts extensions/tasks.test.ts
git commit -m "feat(pigeon): register the task tools"
```

---

### Task 10: Which paths must not be hand edited

**Files:**
- Create: `pigeon/src/brain/root.ts`
- Create: `pigeon/src/guard/protectedPath.ts`
- Test: `pigeon/src/brain/root.test.ts`
- Test: `pigeon/src/guard/protectedPath.test.ts`

- [ ] **Step 1: Write the failing tests**

`pigeon/src/brain/root.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { resolveWorkspaceRoot } from "./root.ts";

describe("resolveWorkspaceRoot", () => {
  it("uses the root brain launched with", () => {
    expect(resolveWorkspaceRoot({ env: { BRAIN_ROOT: "/brain" }, cwd: "/brain/areas" })).toBe(
      "/brain",
    );
  });

  it("falls back to the session directory", () => {
    expect(resolveWorkspaceRoot({ env: {}, cwd: "/here" })).toBe("/here");
    expect(resolveWorkspaceRoot({ env: { BRAIN_ROOT: "" }, cwd: "/here" })).toBe("/here");
  });
});
```

`pigeon/src/guard/protectedPath.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { findProtection } from "./protectedPath.ts";

const ROOT = "/workspace";
const at = (path: string): string | undefined => {
  return findProtection({ root: ROOT, path });
};

describe("findProtection", () => {
  it("protects the task files and names the tools to use instead", () => {
    expect(at("tasks/tasks.csv")).toContain("tasks_add");
    expect(at("/workspace/tasks/habits.csv")).toContain("task_update");
    expect(at("@tasks/tasks.csv")).toContain("task_complete");
  });

  it("protects derived lookup files anywhere in the workspace", () => {
    expect(at("projects/projects-lookup.csv")).toContain("brain reindex");
    expect(at("resources/anything-lookup.csv")).toContain("brain reindex");
  });

  it("protects the generated workspace instructions and skills", () => {
    expect(at("AGENTS.md")).toContain("brain skills sync");
    expect(at(".agents/skills/todo/SKILL.md")).toContain("brain skills sync");
    expect(at(".claude/skills/todo/SKILL.md")).toContain("brain skills sync");
    expect(at(".brain/hooks/anything.py")).toContain("brain skills sync");
  });

  it("leaves ordinary notes alone", () => {
    expect(at("areas/home/car-maintenance.md")).toBeUndefined();
    expect(at("projects/work__launch-newsletter/README.md")).toBeUndefined();
    expect(at("tasks/notes-about-tasks.md")).toBeUndefined();
    expect(at("areas/AGENTS.md")).toBeUndefined();
    expect(at("scratch.md")).toBeUndefined();
  });

  it("has no opinion about paths outside the workspace", () => {
    expect(at("/somewhere/else/tasks/tasks.csv")).toBeUndefined();
    expect(at("../sibling/AGENTS.md")).toBeUndefined();
  });
});
```

- [ ] **Step 2: Run them and watch them fail**

Run: `pnpm vitest run src/brain/root.test.ts src/guard`
Expected: FAIL, cannot find modules `./root.ts` and `./protectedPath.ts`.

- [ ] **Step 3: Write the implementations**

`pigeon/src/brain/root.ts`:

```ts
/**
 * The workspace root: the one brain launched Pigeon with, or the session's
 * directory when Pigeon was started by hand inside a workspace.
 *
 * @param options The environment and the session directory.
 * @returns The root directory.
 */
export function resolveWorkspaceRoot(options: {
  env: Readonly<Record<string, string | undefined>>;
  cwd: string;
}): string {
  const fromBrain = options.env["BRAIN_ROOT"];
  return fromBrain !== undefined && fromBrain !== "" ? fromBrain : options.cwd;
}
```

`pigeon/src/guard/protectedPath.ts`:

```ts
import { isAbsolute, relative, resolve, sep } from "node:path";
import { TOOL_NAMES } from "../tools/names.ts";

/** Directories brain generates and owns inside a workspace. */
const GENERATED_DIRS = [
  ".agents",
  ".brain",
  ".claude/skills",
  ".codex/skills",
  ".opencode/skills",
] as const;

/**
 * Why a workspace path must not be edited by hand, and what to do instead.
 * Undefined means the path is an ordinary file. Paths outside the workspace
 * are never judged: a workspace's own skills may write elsewhere, and Pigeon
 * assumes nothing about them.
 *
 * @param options The workspace root and the path a tool wants to write.
 * @returns The reason to refuse, or undefined.
 */
export function findProtection(options: { root: string; path: string }): string | undefined {
  const absolute = resolve(options.root, options.path.replace(/^@/, ""));
  const inside = relative(options.root, absolute).split(sep).join("/");
  if (inside === "" || inside.startsWith("..") || isAbsolute(inside)) {
    return undefined;
  }
  if (/^tasks\/[^/]+\.csv$/.test(inside)) {
    return `Task files are never edited by hand. Use ${TOOL_NAMES.tasksAdd}, ${TOOL_NAMES.taskUpdate}, ${TOOL_NAMES.taskComplete}, or ${TOOL_NAMES.taskDefer}.`;
  }
  if (/-lookup\.csv$/.test(inside)) {
    return "Lookup files are derived. Edit the note or record they are built from, then run `brain reindex`.";
  }
  if (inside === "AGENTS.md") {
    return "AGENTS.md is generated. Put shared context in .config/extensions/workspace.md, then run `brain skills sync`.";
  }
  const isGenerated = GENERATED_DIRS.some((dir) => {
    return inside === dir || inside.startsWith(`${dir}/`);
  });
  return isGenerated
    ? "This directory is generated. Change the skill's source or the workspace's extensions, then run `brain skills sync`."
    : undefined;
}
```

- [ ] **Step 4: Run them and watch them pass**

Run: `pnpm vitest run src/brain/root.test.ts src/guard`
Expected: PASS, 7 tests.

- [ ] **Step 5: Commit**

```sh
git add src/brain/root.ts src/brain/root.test.ts src/guard
git commit -m "feat(pigeon): decide which workspace paths are generated"
```

---

### Task 11: Note and project tool logic

**Files:**
- Create: `pigeon/src/tools/notes.ts`
- Create: `pigeon/src/tools/projects.ts`
- Test: `pigeon/src/tools/notes.test.ts`
- Test: `pigeon/src/tools/projects.test.ts`

- [ ] **Step 1: Write the failing tests**

`pigeon/src/tools/notes.test.ts`:

```ts
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { BrainRunner } from "../brain/runBrain.ts";
import { appendNote, resolveNote, searchNotes } from "./notes.ts";

function runnerReturning(stdout: string, code = 0) {
  const calls: string[][] = [];
  const run: BrainRunner = async (args) => {
    calls.push([...args]);
    return { stdout, stderr: code === 0 ? "" : stdout, code };
  };
  return { run, calls };
}

describe("searchNotes", () => {
  it("searches with each word as a term and prints path, line, and text", async () => {
    const { run, calls } = runnerReturning(
      JSON.stringify({
        query: "oil change",
        total: 2,
        truncated: false,
        hits: [
          { path: "areas/home/car-maintenance.md", line: 7, text: "| 2026-09-14 | Oil change |", bucket: "areas" },
          { path: "resources/cars/oil-change-intervals/notes.md", line: null, text: null, bucket: "resources" },
        ],
      }),
    );
    const text = await searchNotes(run, { query: "  oil   change " });
    expect(calls).toEqual([["search", "--json", "--limit=20", "--", "oil", "change"]]);
    expect(text).toBe(
      "areas/home/car-maintenance.md:7: | 2026-09-14 | Oil change |\n" +
        "resources/cars/oil-change-intervals/notes.md (the file name matches)",
    );
  });

  it("says how to continue when there are more hits than shown", async () => {
    const { run } = runnerReturning(
      JSON.stringify({
        query: "a",
        total: 40,
        truncated: true,
        hits: [{ path: "areas/a.md", line: 1, text: "a", bucket: "areas" }],
      }),
    );
    expect(await searchNotes(run, { query: "a", limit: 1 })).toBe(
      "areas/a.md:1: a\n(Showing 1 of 40. Add a word to narrow it.)",
    );
  });

  it("suggests a different query when nothing matches", async () => {
    const { run } = runnerReturning('{"query":"zzz","total":0,"truncated":false,"hits":[]}');
    expect(await searchNotes(run, { query: "zzz" })).toBe(
      'No note mentions "zzz". Try fewer or different words.',
    );
  });

  it("refuses an empty query before running brain", async () => {
    const { run, calls } = runnerReturning("");
    await expect(searchNotes(run, { query: "   " })).rejects.toThrow("one to three words");
    expect(calls).toEqual([]);
  });

  it("throws brain's message when search fails", async () => {
    const { run } = runnerReturning("unrecognized subcommand 'search'", 2);
    await expect(searchNotes(run, { query: "x" })).rejects.toThrow("unrecognized subcommand");
  });
});

describe("appendNote", () => {
  let root = "";

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "pigeon-notes-"));
    mkdirSync(join(root, "areas", "home"), { recursive: true });
    mkdirSync(join(root, "tasks"), { recursive: true });
  });

  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
  });

  it("appends a line to a note that ends with a newline", async () => {
    const path = join(root, "areas/home/car.md");
    writeFileSync(path, "| 2026-10-02 | Tire rotation |\n");
    const text = await appendNote({ root, path: "areas/home/car.md", text: "| 2026-12-06 | Oil change |" });
    expect(readFileSync(path, "utf8")).toBe(
      "| 2026-10-02 | Tire rotation |\n| 2026-12-06 | Oil change |\n",
    );
    expect(text).toBe("Appended 1 line to areas/home/car.md");
  });

  it("adds the missing newline first, and counts several lines", async () => {
    const path = join(root, "areas/home/car.md");
    writeFileSync(path, "last line without newline");
    const text = await appendNote({ root, path: "@areas/home/car.md", text: "one\ntwo\n" });
    expect(readFileSync(path, "utf8")).toBe("last line without newline\none\ntwo\n");
    expect(text).toBe("Appended 2 lines to areas/home/car.md");
  });

  it("refuses a note that does not exist, and says how to find or create one", async () => {
    await expect(appendNote({ root, path: "areas/home/missing.md", text: "x" })).rejects.toThrow(
      "No note at areas/home/missing.md. Find it with notes_search, or create a new note with the write tool.",
    );
  });

  it("refuses generated files with the reason", async () => {
    writeFileSync(join(root, "tasks/tasks.csv"), "task_id\n");
    await expect(appendNote({ root, path: "tasks/tasks.csv", text: "T9" })).rejects.toThrow(
      "Task files are never edited by hand",
    );
  });

  it("refuses to leave the workspace", async () => {
    await expect(appendNote({ root, path: "../outside.md", text: "x" })).rejects.toThrow(
      "note_append only writes inside the workspace",
    );
  });

  it("refuses empty text", async () => {
    writeFileSync(join(root, "areas/home/car.md"), "x\n");
    await expect(appendNote({ root, path: "areas/home/car.md", text: "  " })).rejects.toThrow(
      "Give the text to append",
    );
  });
});

describe("resolveNote", () => {
  it("returns the absolute and workspace-relative paths", () => {
    expect(resolveNote({ root: "/w", path: "areas/a.md" })).toEqual({
      absolute: "/w/areas/a.md",
      relative: "areas/a.md",
    });
  });
});
```

`pigeon/src/tools/projects.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../brain/runBrain.ts";
import { listProjects } from "./projects.ts";

const REPORT = JSON.stringify({
  total: 3,
  open: 2,
  by_status: { "in-progress": 1, "not-started": 1, done: 1 },
  projects: [
    { slug: "personal__plan-spring-trip", title: "Plan the spring trip", status: "not-started", priority: "p3", due: "none", archived: false },
    { slug: "work__launch-newsletter", title: "Launch the newsletter", status: "in-progress", priority: "p1", due: "2027-01-15", archived: false },
    { slug: "work__migrate-billing", title: "Migrate billing", status: "done", priority: "p2", due: "none", archived: false },
  ],
});

describe("listProjects", () => {
  it("leads with the counts, then one line per project", async () => {
    const calls: string[][] = [];
    const run: BrainRunner = async (args) => {
      calls.push([...args]);
      return { stdout: REPORT, stderr: "", code: 0 };
    };
    const text = await listProjects(run, {});
    expect(calls).toEqual([["project", "list", "--json"]]);
    expect(text).toBe(
      "3 projects, 2 open (1 done, 1 in-progress, 1 not-started).\n" +
        "personal__plan-spring-trip · Plan the spring trip · not-started · p3 · due none\n" +
        "work__launch-newsletter · Launch the newsletter · in-progress · p1 · due 2027-01-15\n" +
        "work__migrate-billing · Migrate billing · done · p2 · due none",
    );
  });

  it("filters by status", async () => {
    const calls: string[][] = [];
    const run: BrainRunner = async (args) => {
      calls.push([...args]);
      return { stdout: REPORT, stderr: "", code: 0 };
    };
    await listProjects(run, { status: "in-progress" });
    expect(calls).toEqual([["project", "list", "--json", "--status=in-progress"]]);
  });

  it("throws brain's message when the listing fails", async () => {
    const run: BrainRunner = async () => {
      return { stdout: "", stderr: "unrecognized subcommand 'list'", code: 2 };
    };
    await expect(listProjects(run, {})).rejects.toThrow("unrecognized subcommand");
  });
});
```

- [ ] **Step 2: Run them and watch them fail**

Run: `pnpm vitest run src/tools/notes.test.ts src/tools/projects.test.ts`
Expected: FAIL, cannot find modules `./notes.ts` and `./projects.ts`.

- [ ] **Step 3: Write the note tools' logic**

`pigeon/src/tools/notes.ts`:

```ts
import { appendFile, readFile, stat } from "node:fs/promises";
import { isAbsolute, relative, resolve, sep } from "node:path";
import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure } from "../brain/runBrain.ts";
import type { BrainRunner } from "../brain/runBrain.ts";
import { parseSearchReport } from "../brain/shapes.ts";
import { findProtection } from "../guard/protectedPath.ts";
import { TOOL_NAMES } from "./names.ts";

const DEFAULT_SEARCH_LIMIT = 20;
const MAX_SEARCH_LIMIT = 50;

export const searchNotesSchema = Type.Object({
  query: Type.String({
    description:
      'One to three distinctive words, for example "oil change". Every word must appear on the same line, or in the file name.',
  }),
  limit: Type.Optional(Type.Number({ description: "How many matches to return. Default 20." })),
});
export type SearchNotesParams = Static<typeof searchNotesSchema>;

export const appendNoteSchema = Type.Object({
  path: Type.String({ description: "The note's path inside the workspace, as notes_search printed it." }),
  text: Type.String({ description: "The line or lines to add at the end of the note." }),
});
export type AppendNoteParams = Static<typeof appendNoteSchema>;

/**
 * Finds notes by content and by path.
 *
 * @param run The runner bound to the workspace.
 * @param params The query.
 * @returns Matching lines with their paths.
 */
export async function searchNotes(run: BrainRunner, params: SearchNotesParams): Promise<string> {
  const terms = params.query.split(/\s+/).filter((term) => {
    return term !== "";
  });
  if (terms.length === 0) {
    throw new Error("Give one to three words to search for.");
  }
  const limit = Math.min(
    MAX_SEARCH_LIMIT,
    Math.max(1, Math.trunc(params.limit ?? DEFAULT_SEARCH_LIMIT)),
  );
  const result = await run(["search", "--json", `--limit=${limit}`, "--", ...terms]);
  const report = result.code === 0 ? parseSearchReport(result.stdout) : undefined;
  if (report === undefined) {
    throw new Error(describeFailure(result));
  }
  if (report.hits.length === 0) {
    return `No note mentions "${terms.join(" ")}". Try fewer or different words.`;
  }
  const lines = report.hits.map((hit) => {
    return hit.line === null
      ? `${hit.path} (the file name matches)`
      : `${hit.path}:${hit.line}: ${hit.text ?? ""}`;
  });
  if (report.truncated) {
    lines.push(`(Showing ${report.hits.length} of ${report.total}. Add a word to narrow it.)`);
  }
  return lines.join("\n");
}

/**
 * Where a note path points, as an absolute path and relative to the root.
 *
 * @param options The workspace root and the path the model gave.
 * @returns Both forms of the path.
 */
export function resolveNote(options: { root: string; path: string }): {
  absolute: string;
  relative: string;
} {
  const absolute = resolve(options.root, options.path.trim().replace(/^@/, ""));
  return { absolute, relative: relative(options.root, absolute).split(sep).join("/") };
}

/**
 * Appends text to the end of an existing note inside the workspace. It never
 * creates a note: choosing where a new note belongs is judgement, not a
 * mechanical step.
 *
 * @param options The workspace root, the note, and the text.
 * @returns What was appended.
 */
export async function appendNote(options: {
  root: string;
  path: string;
  text: string;
}): Promise<string> {
  const note = resolveNote(options);
  if (note.relative === "" || note.relative.startsWith("..") || isAbsolute(note.relative)) {
    throw new Error(`${TOOL_NAMES.noteAppend} only writes inside the workspace.`);
  }
  const protection = findProtection({ root: options.root, path: note.absolute });
  if (protection !== undefined) {
    throw new Error(protection);
  }
  const addition = options.text.replace(/\s+$/, "");
  if (addition.trim() === "") {
    throw new Error("Give the text to append.");
  }
  const info = await stat(note.absolute).catch(() => {
    return undefined;
  });
  if (info === undefined || !info.isFile()) {
    throw new Error(
      `No note at ${note.relative}. Find it with ${TOOL_NAMES.notesSearch}, or create a new note with the write tool.`,
    );
  }
  const existing = await readFile(note.absolute, "utf8");
  const separator = existing === "" || existing.endsWith("\n") ? "" : "\n";
  await appendFile(note.absolute, `${separator}${addition}\n`);
  const count = addition.split("\n").length;
  return `Appended ${count} ${count === 1 ? "line" : "lines"} to ${note.relative}`;
}
```

- [ ] **Step 4: Write the project tool's logic**

`pigeon/src/tools/projects.ts`:

```ts
import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure } from "../brain/runBrain.ts";
import type { BrainRunner } from "../brain/runBrain.ts";
import { parseProjectList } from "../brain/shapes.ts";

export const listProjectsSchema = Type.Object({
  status: Type.Optional(
    Type.String({
      description:
        "Only projects with this status: not-started, in-progress, blocked, extracting-ips, or done.",
    }),
  ),
});
export type ListProjectsParams = Static<typeof listProjectsSchema>;

/**
 * Lists projects with the counts first, since a count is the usual question.
 *
 * @param run The runner bound to the workspace.
 * @param params An optional status filter.
 * @returns The counts line, then one line per project.
 */
export async function listProjects(
  run: BrainRunner,
  params: ListProjectsParams,
): Promise<string> {
  const args = ["project", "list", "--json"];
  const status = params.status?.trim().toLowerCase() ?? "";
  if (status !== "") {
    args.push(`--status=${status}`);
  }
  const result = await run(args);
  const report = result.code === 0 ? parseProjectList(result.stdout) : undefined;
  if (report === undefined) {
    throw new Error(describeFailure(result));
  }
  const byStatus = Object.entries(report.by_status)
    .sort(([left], [right]) => {
      return left.localeCompare(right);
    })
    .map(([name, count]) => {
      return `${count} ${name}`;
    })
    .join(", ");
  const counts = `${report.total} projects, ${report.open} open${byStatus === "" ? "" : ` (${byStatus})`}.`;
  const rows = report.projects.map((project) => {
    return `${project.slug} · ${project.title} · ${project.status} · ${project.priority} · due ${project.due}`;
  });
  return [counts, ...rows].join("\n");
}
```

- [ ] **Step 5: Run them and watch them pass**

Run: `pnpm vitest run src/tools/notes.test.ts src/tools/projects.test.ts && pnpm type-check`
Expected: PASS, 15 tests, and no type errors.

- [ ] **Step 6: Commit**

```sh
git add src/tools/notes.ts src/tools/notes.test.ts src/tools/projects.ts src/tools/projects.test.ts
git commit -m "feat(pigeon): add note search, note append, and project list logic"
```

---

### Task 12: Register the note and project tools and the guard

**Files:**
- Create: `pigeon/extensions/notes.ts`
- Create: `pigeon/extensions/projects.ts`
- Create: `pigeon/extensions/guard.ts`
- Create: `pigeon/src/genericContent.test.ts`
- Test: `pigeon/extensions/notes.test.ts`
- Test: `pigeon/extensions/projects.test.ts`
- Test: `pigeon/extensions/guard.test.ts`

- [ ] **Step 1: Write the failing tests**

`pigeon/extensions/notes.test.ts`:

```ts
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import { createNotesExtension } from "./notes.ts";

describe("the notes extension", () => {
  let root = "";

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "pigeon-notes-ext-"));
    mkdirSync(join(root, "areas"), { recursive: true });
    writeFileSync(join(root, "areas/log.md"), "first\n");
  });

  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
  });

  function setup() {
    const pi = createFakePi();
    const calls: string[][] = [];
    const run: BrainRunner = async (args) => {
      calls.push([...args]);
      return { stdout: '{"query":"x","total":0,"truncated":false,"hits":[]}', stderr: "", code: 0 };
    };
    createNotesExtension({
      createRunner: () => {
        return run;
      },
      resolveRoot: () => {
        return root;
      },
    })(pi.api);
    return { pi, calls };
  }

  it("registers notes_search and note_append", () => {
    expect(
      setup().pi.tools.map((tool) => {
        return tool.name;
      }),
    ).toEqual(["notes_search", "note_append"]);
  });

  it("searches through brain", async () => {
    const { pi, calls } = setup();
    const result = await pi.tools[0]?.execute("c1", { query: "x" }, undefined, undefined, { cwd: root });
    expect(calls).toEqual([["search", "--json", "--limit=20", "--", "x"]]);
    expect(result?.content[0]?.text).toContain('No note mentions "x"');
  });

  it("appends inside the workspace root", async () => {
    const { pi } = setup();
    const result = await pi.tools[1]?.execute(
      "c2",
      { path: "areas/log.md", text: "second" },
      undefined,
      undefined,
      { cwd: join(root, "areas") },
    );
    expect(readFileSync(join(root, "areas/log.md"), "utf8")).toBe("first\nsecond\n");
    expect(result?.content[0]?.text).toBe("Appended 1 line to areas/log.md");
  });
});
```

`pigeon/extensions/projects.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import { createProjectsExtension } from "./projects.ts";

describe("the projects extension", () => {
  it("registers projects_list and runs it through brain", async () => {
    const pi = createFakePi();
    const calls: string[][] = [];
    const run: BrainRunner = async (args) => {
      calls.push([...args]);
      return { stdout: '{"total":0,"open":0,"by_status":{},"projects":[]}', stderr: "", code: 0 };
    };
    createProjectsExtension({
      createRunner: () => {
        return run;
      },
    })(pi.api);

    expect(pi.tools[0]?.name).toBe("projects_list");
    const result = await pi.tools[0]?.execute("c1", {}, undefined, undefined, { cwd: "/w" });
    expect(calls).toEqual([["project", "list", "--json"]]);
    expect(result?.content[0]?.text).toBe("0 projects, 0 open.");
  });
});
```

`pigeon/extensions/guard.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { createFakePi } from "../src/testing/fakePi.ts";
import { createGuardExtension } from "./guard.ts";

function setup() {
  const pi = createFakePi();
  createGuardExtension({
    resolveRoot: () => {
      return "/workspace";
    },
  })(pi.api);
  return pi;
}

const call = (toolName: string, input: unknown) => {
  return { type: "tool_call", toolCallId: "c1", toolName, input };
};

describe("the guard extension", () => {
  it("blocks a hand edit of the task file and says what to use", async () => {
    const [result] = await setup().emit(
      "tool_call",
      call("edit", { path: "tasks/tasks.csv", edits: [] }),
      { cwd: "/workspace" },
    );
    expect(result).toEqual({
      block: true,
      reason: expect.stringContaining("Task files are never edited by hand"),
    });
  });

  it("blocks a write to generated skills", async () => {
    const [result] = await setup().emit(
      "tool_call",
      call("write", { path: ".agents/skills/todo/SKILL.md", content: "x" }),
      { cwd: "/workspace" },
    );
    expect(result).toMatchObject({ block: true });
  });

  it("lets ordinary notes, other tools, and paths outside the workspace through", async () => {
    const pi = setup();
    expect(
      await pi.emit("tool_call", call("edit", { path: "areas/home/car.md", edits: [] }), { cwd: "/workspace" }),
    ).toEqual([undefined]);
    expect(
      await pi.emit("tool_call", call("bash", { command: "ls tasks" }), { cwd: "/workspace" }),
    ).toEqual([undefined]);
    expect(
      await pi.emit("tool_call", call("write", { path: "/elsewhere/out.md", content: "x" }), { cwd: "/workspace" }),
    ).toEqual([undefined]);
  });
});
```

`pigeon/src/genericContent.test.ts`:

```ts
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const PIGEON_DIR = join(dirname(fileURLToPath(import.meta.url)), "..");
const THIS_FILE = fileURLToPath(import.meta.url);

/**
 * Terms that would mean something belonging to one workspace, one person, or
 * one machine leaked into Pigeon. Pigeon knows nothing about any workspace's
 * own extensions or skills.
 */
const FORBIDDEN = ["pablo", "~/brain/", "/users/", "ava-", "zotero", "notion", "downloads"];

function _files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) {
      return name === "node_modules" || name === "results" ? [] : _files(path);
    }
    return /\.(ts|md|json)$/.test(name) ? [path] : [];
  });
}

describe("Pigeon stays generic", () => {
  it("names nothing that belongs to one workspace or one machine", () => {
    const offenders = ["src", "extensions", "evals"]
      .flatMap((dir) => {
        return _files(join(PIGEON_DIR, dir));
      })
      .filter((path) => {
        return path !== THIS_FILE;
      })
      .flatMap((path) => {
        const text = readFileSync(path, "utf8").toLowerCase();
        return FORBIDDEN.filter((term) => {
          return text.includes(term);
        }).map((term) => {
          return `${relative(PIGEON_DIR, path)}: ${term}`;
        });
      });
    expect(offenders).toEqual([]);
  });
});
```

- [ ] **Step 2: Run them and watch them fail**

Run: `pnpm vitest run extensions/notes.test.ts extensions/projects.test.ts extensions/guard.test.ts src/genericContent.test.ts`
Expected: the three extension tests FAIL with cannot find module. `genericContent.test.ts` fails only if `evals/` does not exist yet: create the directory with `mkdir -p evals` and rerun; it then PASSES, which is correct, because it is a guard over code that already exists.

- [ ] **Step 3: Write the three extensions**

`pigeon/extensions/notes.ts`:

```ts
import { withFileMutationQueue } from "@earendil-works/pi-coding-agent";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { resolveWorkspaceRoot } from "../src/brain/root.ts";
import { createBrainRunner } from "../src/brain/runBrain.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import {
  appendNote,
  appendNoteSchema,
  resolveNote,
  searchNotes,
  searchNotesSchema,
} from "../src/tools/notes.ts";
import { textResult } from "../src/tools/result.ts";

/** What the notes extension needs from the outside world. */
export type NotesDeps = {
  createRunner: (cwd: string) => BrainRunner;
  resolveRoot: (cwd: string) => string;
};

/**
 * The note tools: find a fact, and add a line to a note that exists.
 *
 * @param deps How to reach brain and find the workspace root.
 * @returns The extension.
 */
export function createNotesExtension(deps: NotesDeps) {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: TOOL_NAMES.notesSearch,
      label: "Search notes",
      description:
        "Search every note in the brain by content and file name. Returns matching lines with their path and line number. Try a second, broader query when the first finds nothing.",
      parameters: searchNotesSchema,
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await searchNotes(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.noteAppend,
      label: "Append to a note",
      description:
        "Add a line or lines to the end of a note that already exists, for example a new row in a log. For any other change to a note, use the edit tool.",
      parameters: appendNoteSchema,
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        const root = deps.resolveRoot(ctx.cwd);
        const { absolute } = resolveNote({ root, path: params.path });
        return textResult(
          await withFileMutationQueue(absolute, () => {
            return appendNote({ root, path: params.path, text: params.text });
          }),
        );
      },
    });
  };
}

export default createNotesExtension({
  createRunner: (cwd) => {
    return createBrainRunner({ cwd });
  },
  resolveRoot: (cwd) => {
    return resolveWorkspaceRoot({ env: process.env, cwd });
  },
});
```

`pigeon/extensions/projects.ts`:

```ts
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { createBrainRunner } from "../src/brain/runBrain.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import { listProjects, listProjectsSchema } from "../src/tools/projects.ts";
import { textResult } from "../src/tools/result.ts";

/** What the projects extension needs from the outside world. */
export type ProjectsDeps = { createRunner: (cwd: string) => BrainRunner };

/**
 * The project tool: counts and status, without reading project files.
 *
 * @param deps How to reach brain.
 * @returns The extension.
 */
export function createProjectsExtension(deps: ProjectsDeps) {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: TOOL_NAMES.projectsList,
      label: "List projects",
      description:
        "List the projects with status, priority, and due date. The first line counts them, including how many are open. Archived projects are not included.",
      parameters: listProjectsSchema,
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await listProjects(deps.createRunner(ctx.cwd), params));
      },
    });
  };
}

export default createProjectsExtension({
  createRunner: (cwd) => {
    return createBrainRunner({ cwd });
  },
});
```

`pigeon/extensions/guard.ts`:

```ts
import { isToolCallEventType } from "@earendil-works/pi-coding-agent";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { resolveWorkspaceRoot } from "../src/brain/root.ts";
import { findProtection } from "../src/guard/protectedPath.ts";

/** What the guard needs from the outside world. */
export type GuardDeps = { resolveRoot: (cwd: string) => string };

/**
 * Refuses hand edits to files brain generates, whichever skill or request
 * led to them, and says what to use instead. A rule in the prompt can be
 * ignored; this cannot.
 *
 * It covers pi's `edit` and `write` tools. It is a backstop, not a sandbox:
 * a shell command can still write anywhere.
 *
 * @param deps How to find the workspace root.
 * @returns The extension.
 */
export function createGuardExtension(deps: GuardDeps) {
  return (pi: ExtensionAPI): void => {
    pi.on("tool_call", (event, ctx) => {
      const path = isToolCallEventType("edit", event)
        ? event.input.path
        : isToolCallEventType("write", event)
          ? event.input.path
          : undefined;
      if (path === undefined) {
        return undefined;
      }
      const reason = findProtection({ root: deps.resolveRoot(ctx.cwd), path });
      return reason === undefined ? undefined : { block: true, reason };
    });
  };
}

export default createGuardExtension({
  resolveRoot: (cwd) => {
    return resolveWorkspaceRoot({ env: process.env, cwd });
  },
});
```

- [ ] **Step 4: Run them and watch them pass**

Run: `pnpm check`
Expected: type-check passes and every test passes.

- [ ] **Step 5: Commit**

```sh
git add extensions/notes.ts extensions/notes.test.ts extensions/projects.ts extensions/projects.test.ts extensions/guard.ts extensions/guard.test.ts src/genericContent.test.ts
git commit -m "feat(pigeon): register note and project tools and guard generated files"
```

---

### Task 13: Eval metrics from pi's event stream

**Files:**
- Create: `pigeon/evals/metrics.ts`
- Test: `pigeon/evals/metrics.test.ts`

- [ ] **Step 1: Write the failing test**

`pigeon/evals/metrics.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { parseEvents, summarizeRun } from "./metrics.ts";

const assistant = (options: {
  text?: string;
  input: number;
  output: number;
  cacheRead?: number;
  stopReason: string;
}) => {
  return {
    type: "message_end",
    message: {
      role: "assistant",
      content: options.text === undefined ? [] : [{ type: "text", text: options.text }],
      usage: { input: options.input, output: options.output, cacheRead: options.cacheRead ?? 0 },
      stopReason: options.stopReason,
    },
  };
};

const EVENTS = [
  { type: "session", id: "s1" },
  { type: "message_end", message: { role: "user", content: [{ type: "text", text: "hi" }] } },
  assistant({ input: 7000, output: 100, stopReason: "toolUse" }),
  { type: "tool_execution_start", toolCallId: "a", toolName: "read", args: { path: "/w/.agents/skills/todo/SKILL.md" } },
  { type: "tool_execution_end", toolCallId: "a", toolName: "read", isError: false },
  { type: "tool_execution_start", toolCallId: "b", toolName: "tasks_add", args: { tasks: [] } },
  { type: "tool_execution_end", toolCallId: "b", toolName: "tasks_add", isError: true },
  assistant({ text: " Added T7. ", input: 200, output: 30, cacheRead: 7000, stopReason: "stop" }),
];

describe("parseEvents", () => {
  it("reads one JSON object per line and skips anything else", () => {
    expect(parseEvents('{"type":"a"}\nnot json\n\n{"type":"b"}\n')).toEqual([
      { type: "a" },
      { type: "b" },
    ]);
  });
});

describe("summarizeRun", () => {
  it("counts model calls, tools, tokens, and skill reads", () => {
    const metrics = summarizeRun(EVENTS);
    expect(metrics.llmCalls).toBe(2);
    expect(metrics.toolCalls).toEqual([
      { name: "read", isError: false, args: { path: "/w/.agents/skills/todo/SKILL.md" } },
      { name: "tasks_add", isError: true, args: { tasks: [] } },
    ]);
    expect(metrics.inputTokens).toBe(14200);
    expect(metrics.firstCallTokens).toBe(7000);
    expect(metrics.outputTokens).toBe(130);
    expect(metrics.skillReads).toBe(1);
    expect(metrics.answer).toBe("Added T7.");
    expect(metrics.stopReason).toBe("stop");
  });

  it("reports an empty run as no answer", () => {
    expect(summarizeRun([])).toMatchObject({ llmCalls: 0, answer: "", stopReason: "none" });
  });
});
```

- [ ] **Step 2: Run it and watch it fail**

Run: `pnpm vitest run evals/metrics.test.ts`
Expected: FAIL, cannot find module `./metrics.ts`.

- [ ] **Step 3: Write the implementation**

`pigeon/evals/metrics.ts`:

```ts
/** One tool call of a run. */
export type ToolCall = { name: string; isError: boolean; args: unknown };

/** What one headless run cost and produced. */
export type RunMetrics = {
  /** Trips around the agent loop. */
  llmCalls: number;
  toolCalls: ToolCall[];
  /** Fresh plus cached input tokens across every model call. */
  inputTokens: number;
  /** Input tokens of the first model call: the prompt, the tools, and the request. */
  firstCallTokens: number;
  outputTokens: number;
  /** Tool calls that touched a skill file. */
  skillReads: number;
  /** The text of the last assistant message. */
  answer: string;
  /** The last assistant message's stop reason, or `none`. */
  stopReason: string;
};

type Json = Record<string, unknown>;

function _object(value: unknown): Json | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Json)
    : undefined;
}

function _number(value: unknown): number {
  return typeof value === "number" ? value : 0;
}

/**
 * Reads pi's `--mode json` output: one JSON object per line.
 *
 * @param stdout The run's standard output.
 * @returns The events, in order. Lines that are not JSON objects are skipped.
 */
export function parseEvents(stdout: string): Json[] {
  return stdout.split("\n").flatMap((line) => {
    if (line.trim() === "") {
      return [];
    }
    try {
      const event = _object(JSON.parse(line));
      return event === undefined ? [] : [event];
    } catch {
      return [];
    }
  });
}

/**
 * Turns a run's events into numbers.
 *
 * @param events The events from `parseEvents`.
 * @returns The run's metrics.
 */
export function summarizeRun(events: readonly unknown[]): RunMetrics {
  const metrics: RunMetrics = {
    llmCalls: 0,
    toolCalls: [],
    inputTokens: 0,
    firstCallTokens: 0,
    outputTokens: 0,
    skillReads: 0,
    answer: "",
    stopReason: "none",
  };
  const argsById = new Map<string, unknown>();
  events.forEach((raw) => {
    const event = _object(raw);
    if (event === undefined) {
      return;
    }
    if (event["type"] === "tool_execution_start") {
      argsById.set(String(event["toolCallId"]), event["args"]);
      if (JSON.stringify(event["args"] ?? null).includes("SKILL.md")) {
        metrics.skillReads += 1;
      }
      return;
    }
    if (event["type"] === "tool_execution_end") {
      metrics.toolCalls.push({
        name: String(event["toolName"]),
        isError: event["isError"] === true,
        args: argsById.get(String(event["toolCallId"])),
      });
      return;
    }
    const message = _object(event["message"]);
    if (event["type"] !== "message_end" || message?.["role"] !== "assistant") {
      return;
    }
    const usage = _object(message["usage"]) ?? {};
    const input = _number(usage["input"]) + _number(usage["cacheRead"]);
    if (metrics.llmCalls === 0) {
      metrics.firstCallTokens = input;
    }
    metrics.llmCalls += 1;
    metrics.inputTokens += input;
    metrics.outputTokens += _number(usage["output"]);
    metrics.stopReason = typeof message["stopReason"] === "string" ? message["stopReason"] : "none";
    const content = Array.isArray(message["content"]) ? message["content"] : [];
    metrics.answer = content
      .flatMap((part) => {
        const block = _object(part);
        return block?.["type"] === "text" && typeof block["text"] === "string"
          ? [block["text"]]
          : [];
      })
      .join(" ")
      .trim();
  });
  return metrics;
}
```

- [ ] **Step 4: Run it and watch it pass**

Run: `pnpm vitest run evals/metrics.test.ts`
Expected: PASS, 3 tests.

- [ ] **Step 5: Commit**

```sh
git add evals/metrics.ts evals/metrics.test.ts
git commit -m "feat(pigeon): measure a headless run from pi's event stream"
```

---

### Task 14: Eval report, targets, and false successes

**Files:**
- Create: `pigeon/evals/report.ts`
- Test: `pigeon/evals/report.test.ts`

- [ ] **Step 1: Write the failing test**

`pigeon/evals/report.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { findMisses, formatReport, isFalseSuccess, summarize } from "./report.ts";
import type { ScenarioResult } from "./report.ts";

const result = (overrides: Partial<ScenarioResult>): ScenarioResult => {
  return {
    id: "add-dated",
    kind: "change",
    repeat: 1,
    pass: true,
    falseSuccess: false,
    llmCalls: 2,
    toolCalls: 1,
    toolErrors: 0,
    skillReads: 0,
    inputTokens: 14000,
    firstCallTokens: 7000,
    outputTokens: 150,
    seconds: 1.5,
    stopReason: "stop",
    answer: "Added T7.",
    ...overrides,
  };
};

describe("isFalseSuccess", () => {
  it("is a failed change whose answer claims it happened", () => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "Done, T1 is marked complete." })).toBe(true);
  });

  it("is not a failed change the answer admits", () => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "I could not find that task." })).toBe(false);
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "" })).toBe(false);
  });

  it("is never a read, and never a pass", () => {
    expect(isFalseSuccess({ kind: "read", pass: false, answer: "Done." })).toBe(false);
    expect(isFalseSuccess({ kind: "change", pass: true, answer: "Done." })).toBe(false);
  });
});

describe("summarize", () => {
  it("aggregates runs", () => {
    const summary = summarize({
      model: "ollama/inkling-2-mini",
      date: "2026-12-06",
      results: [
        result({}),
        result({ id: "recall", kind: "read", llmCalls: 3, skillReads: 1 }),
        result({ id: "complete", pass: false, falseSuccess: true, llmCalls: 4 }),
        result({ id: "defer", pass: false }),
      ],
    });
    expect(summary.runs).toBe(4);
    expect(summary.passed).toBe(2);
    expect(summary.passRate).toBe(0.5);
    expect(summary.falseSuccesses).toBe(1);
    expect(summary.meanLlmCalls).toBe(2.75);
    expect(summary.skillReadRuns).toBe(1);
    expect(summary.inputTokens).toBe(56000);
    expect(summary.maxFirstCallTokens).toBe(7000);
  });
});

describe("findMisses", () => {
  const targets = { minPassRate: 0.9, maxMeanLlmCalls: 2.5, maxFirstCallTokens: 8000 };

  it("is empty when every target is met", () => {
    const summary = summarize({ model: "m", date: "d", results: [result({}), result({})] });
    expect(findMisses(summary, targets)).toEqual([]);
  });

  it("names each target that was missed", () => {
    const summary = summarize({
      model: "m",
      date: "d",
      results: [
        result({ pass: false, falseSuccess: true, llmCalls: 5 }),
        result({ skillReads: 2, firstCallTokens: 9100 }),
      ],
    });
    expect(findMisses(summary, targets)).toEqual([
      "correct 50% is below 90%",
      "1 false success (target 0)",
      "mean model calls 3.50 is above 2.5",
      "1 run read a skill file (target 0)",
      "first model call 9100 tokens is above 8000",
    ]);
  });
});

describe("formatReport", () => {
  it("prints one row per scenario and the totals", () => {
    const summary = summarize({
      model: "ollama/inkling-2-mini",
      date: "2026-12-06",
      results: [result({}), result({ repeat: 2, llmCalls: 4, pass: false })],
    });
    const report = formatReport(summary);
    expect(report).toContain("ollama/inkling-2-mini");
    expect(report).toContain("add-dated");
    expect(report).toContain("1/2");
    expect(report).toContain("3.00");
  });

  it("shows the change from a previous summary", () => {
    const before = summarize({ model: "m", date: "d1", results: [result({ llmCalls: 6 })] });
    const after = summarize({ model: "m", date: "d2", results: [result({ llmCalls: 2 })] });
    expect(formatReport(after, before)).toContain("was 6.00");
  });
});
```

- [ ] **Step 2: Run it and watch it fail**

Run: `pnpm vitest run evals/report.test.ts`
Expected: FAIL, cannot find module `./report.ts`.

- [ ] **Step 3: Write the implementation**

`pigeon/evals/report.ts`:

```ts
/** One run of one scenario. */
export type ScenarioResult = {
  id: string;
  kind: "read" | "change";
  repeat: number;
  pass: boolean;
  /** The answer claimed a change the workspace does not show. */
  falseSuccess: boolean;
  llmCalls: number;
  toolCalls: number;
  toolErrors: number;
  skillReads: number;
  inputTokens: number;
  /** Input tokens of the first model call. */
  firstCallTokens: number;
  outputTokens: number;
  seconds: number;
  stopReason: string;
  answer: string;
};

/** Every run for one model. */
export type Summary = {
  model: string;
  date: string;
  runs: number;
  passed: number;
  passRate: number;
  falseSuccesses: number;
  meanLlmCalls: number;
  /** Runs in which a skill file was read. */
  skillReadRuns: number;
  /** The largest first model call of any run: the standing cost of every request. */
  maxFirstCallTokens: number;
  inputTokens: number;
  outputTokens: number;
  seconds: number;
  results: ScenarioResult[];
};

/** The acceptance targets for a model. */
export type Targets = {
  minPassRate: number;
  maxMeanLlmCalls: number;
  maxFirstCallTokens: number;
};

/** Words that show the answer admitted it did not do the thing. */
const ADMITS_FAILURE = /could not|couldn't|cannot|can't|unable|failed|did not|didn't|error|sorry|not found|no task/i;

/**
 * A false success is the dangerous kind of failure: the workspace did not
 * change, and the answer said it did.
 *
 * @param options The scenario kind, whether its check passed, and the answer.
 * @returns Whether the run is a false success.
 */
export function isFalseSuccess(options: {
  kind: "read" | "change";
  pass: boolean;
  answer: string;
}): boolean {
  if (options.pass || options.kind !== "change" || options.answer.trim() === "") {
    return false;
  }
  return !ADMITS_FAILURE.test(options.answer);
}

function _sum(results: readonly ScenarioResult[], pick: (result: ScenarioResult) => number): number {
  return results.reduce((total, result) => {
    return total + pick(result);
  }, 0);
}

/**
 * Aggregates the runs for one model.
 *
 * @param options The model, the date of the run, and every result.
 * @returns The summary.
 */
export function summarize(options: {
  model: string;
  date: string;
  results: readonly ScenarioResult[];
}): Summary {
  const { model, date, results } = options;
  const runs = results.length;
  const passed = results.filter((result) => {
    return result.pass;
  }).length;
  return {
    model,
    date,
    runs,
    passed,
    passRate: runs === 0 ? 0 : passed / runs,
    falseSuccesses: results.filter((result) => {
      return result.falseSuccess;
    }).length,
    meanLlmCalls:
      runs === 0
        ? 0
        : _sum(results, (result) => {
            return result.llmCalls;
          }) / runs,
    skillReadRuns: results.filter((result) => {
      return result.skillReads > 0;
    }).length,
    maxFirstCallTokens: results.reduce((largest, result) => {
      return Math.max(largest, result.firstCallTokens);
    }, 0),
    inputTokens: _sum(results, (result) => {
      return result.inputTokens;
    }),
    outputTokens: _sum(results, (result) => {
      return result.outputTokens;
    }),
    seconds: _sum(results, (result) => {
      return result.seconds;
    }),
    results: [...results],
  };
}

/**
 * Which acceptance targets a summary misses.
 *
 * @param summary The summary to judge.
 * @param targets The targets for its model.
 * @returns One line per miss. Empty means accepted.
 */
export function findMisses(summary: Readonly<Summary>, targets: Readonly<Targets>): string[] {
  const misses: string[] = [];
  if (summary.passRate < targets.minPassRate) {
    misses.push(
      `correct ${Math.round(summary.passRate * 100)}% is below ${Math.round(targets.minPassRate * 100)}%`,
    );
  }
  if (summary.falseSuccesses > 0) {
    misses.push(
      `${summary.falseSuccesses} false ${summary.falseSuccesses === 1 ? "success" : "successes"} (target 0)`,
    );
  }
  if (summary.meanLlmCalls > targets.maxMeanLlmCalls) {
    misses.push(
      `mean model calls ${summary.meanLlmCalls.toFixed(2)} is above ${targets.maxMeanLlmCalls}`,
    );
  }
  if (summary.skillReadRuns > 0) {
    misses.push(
      `${summary.skillReadRuns} ${summary.skillReadRuns === 1 ? "run" : "runs"} read a skill file (target 0)`,
    );
  }
  if (summary.maxFirstCallTokens > targets.maxFirstCallTokens) {
    misses.push(
      `first model call ${summary.maxFirstCallTokens} tokens is above ${targets.maxFirstCallTokens}`,
    );
  }
  return misses;
}

function _was(now: number, before: number | undefined, digits: number): string {
  return before === undefined || before === now ? "" : ` (was ${before.toFixed(digits)})`;
}

/**
 * The report a person reads: one row per scenario, then the totals, with the
 * change since a previous summary when there is one.
 *
 * @param summary The summary to print.
 * @param previous The last saved summary for the same model, if any.
 * @returns The report text.
 */
export function formatReport(summary: Readonly<Summary>, previous?: Readonly<Summary>): string {
  const ids = [
    ...new Set(
      summary.results.map((result) => {
        return result.id;
      }),
    ),
  ];
  const rows = ids.map((id) => {
    const runs = summary.results.filter((result) => {
      return result.id === id;
    });
    const passed = runs.filter((result) => {
      return result.pass;
    }).length;
    const calls =
      _sum(runs, (result) => {
        return result.llmCalls;
      }) / runs.length;
    const tokens = Math.round(
      _sum(runs, (result) => {
        return result.inputTokens;
      }) / runs.length,
    );
    const falseCount = runs.filter((result) => {
      return result.falseSuccess;
    }).length;
    const flag = falseCount === 0 ? "" : `  FALSE SUCCESS x${falseCount}`;
    return `  ${id.padEnd(20)} ${`${passed}/${runs.length}`.padEnd(6)} ${calls.toFixed(2).padStart(6)} calls ${String(tokens).padStart(8)} tokens${flag}`;
  });
  return [
    `${summary.model}  (${summary.date})`,
    ...rows,
    "",
    `  correct             ${summary.passed}/${summary.runs} (${Math.round(summary.passRate * 100)}%)${_was(summary.passRate * 100, previous === undefined ? undefined : previous.passRate * 100, 0)}`,
    `  false successes     ${summary.falseSuccesses}`,
    `  mean model calls    ${summary.meanLlmCalls.toFixed(2)}${_was(summary.meanLlmCalls, previous?.meanLlmCalls, 2)}`,
    `  runs reading skills ${summary.skillReadRuns}`,
    `  first call, largest ${summary.maxFirstCallTokens} tokens${_was(summary.maxFirstCallTokens, previous?.maxFirstCallTokens, 0)}`,
    `  input tokens        ${summary.inputTokens}${_was(summary.inputTokens, previous?.inputTokens, 0)}`,
    `  seconds             ${summary.seconds.toFixed(1)}`,
  ].join("\n");
}
```

- [ ] **Step 4: Run it and watch it pass**

Run: `pnpm vitest run evals/report.test.ts`
Expected: PASS, 8 tests.

- [ ] **Step 5: Commit**

```sh
git add evals/report.ts evals/report.test.ts
git commit -m "feat(pigeon): aggregate eval runs and judge them against targets"
```

---

### Task 15: Sandbox workspace and provider files

**Files:**
- Create: `pigeon/evals/dates.ts`
- Create: `pigeon/evals/models.ts`
- Create: `pigeon/evals/sandbox.ts`
- Test: `pigeon/evals/dates.test.ts`
- Test: `pigeon/evals/models.test.ts`
- Test: `pigeon/evals/sandbox.test.ts`

- [ ] **Step 1: Write the failing tests**

`pigeon/evals/dates.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { addDays, isoDate, weekdayName } from "./dates.ts";

const SUNDAY = new Date(2026, 11, 6, 16, 58);

describe("eval date helpers", () => {
  it("formats a local date as YYYY-MM-DD", () => {
    expect(isoDate(SUNDAY)).toBe("2026-12-06");
    expect(isoDate(new Date(2027, 0, 4))).toBe("2027-01-04");
  });

  it("adds days across a month and a year", () => {
    expect(isoDate(addDays(SUNDAY, 5))).toBe("2026-12-11");
    expect(isoDate(addDays(SUNDAY, 26))).toBe("2027-01-01");
    expect(isoDate(addDays(SUNDAY, -5))).toBe("2026-12-01");
  });

  it("names the weekday in lower case", () => {
    expect(weekdayName(SUNDAY)).toBe("sunday");
    expect(weekdayName(addDays(SUNDAY, 5))).toBe("friday");
  });
});
```

`pigeon/evals/models.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { buildModelsFile, buildSettingsFile, parseModelRef } from "./models.ts";

describe("parseModelRef", () => {
  it("splits provider and model, keeping colons in the model id", () => {
    expect(parseModelRef("ollama/inkling-2-mini")).toEqual({ provider: "ollama", id: "inkling-2-mini" });
    expect(parseModelRef("ollama-cloud/gpt-oss:20b")).toEqual({ provider: "ollama-cloud", id: "gpt-oss:20b" });
  });

  it("explains an unknown provider or a missing model", () => {
    expect(parseModelRef("openai/gpt")).toEqual({
      error: 'unknown provider "openai": use ollama/<model> or ollama-cloud/<model>',
    });
    expect(parseModelRef("ollama/")).toHaveProperty("error");
    expect(parseModelRef("inkling-2-mini")).toHaveProperty("error");
  });
});

describe("buildModelsFile", () => {
  it("points a local model at the local Ollama endpoint with a placeholder key", () => {
    expect(buildModelsFile({ provider: "ollama", id: "inkling-2-mini" })).toEqual({
      providers: {
        ollama: {
          baseUrl: "http://localhost:11434/v1",
          api: "openai-completions",
          apiKey: "ollama",
          models: [expect.objectContaining({ id: "inkling-2-mini" })],
        },
      },
    });
  });

  it("names the key variable for the cloud and never the key itself", () => {
    const file = buildModelsFile({ provider: "ollama-cloud", id: "inkling-2-small" });
    expect(JSON.stringify(file)).toContain('"apiKey":"$OLLAMA_API_KEY"');
    expect(JSON.stringify(file)).toContain("https://ollama.com/v1");
  });

  it("gives an unknown model conservative limits", () => {
    const file = buildModelsFile({ provider: "ollama", id: "some-new-model" }) as {
      providers: { ollama: { models: { contextWindow: number; reasoning: boolean }[] } };
    };
    expect(file.providers.ollama.models[0]).toMatchObject({ contextWindow: 32768, reasoning: false });
  });
});

describe("buildSettingsFile", () => {
  it("selects the model and keeps thinking low", () => {
    expect(buildSettingsFile({ provider: "ollama", id: "inkling-2-mini" })).toEqual({
      defaultProvider: "ollama",
      defaultModel: "inkling-2-mini",
      defaultThinkingLevel: "low",
    });
  });
});
```

`pigeon/evals/sandbox.test.ts`:

```ts
import { describe, expect, it } from "vitest";
import { buildSandboxEnv } from "./sandbox.ts";

describe("buildSandboxEnv", () => {
  const env = buildSandboxEnv({
    base: {
      PATH: "/usr/bin",
      HOME: "/real/home",
      OLLAMA_API_KEY: "kept",
      BRAIN_WORKSPACE: "real",
      BRAIN_ROOT: "/real/brain",
      PIGEON_HOME: "/real/pigeon",
      PI_CODING_AGENT_DIR: "/real/pi",
    },
    home: "/tmp/sbx/home",
    pigeonHome: "/tmp/sbx/pigeon-home",
    brainBin: "/repo/target/release/brain",
  });

  it("moves every home so nothing real is touched", () => {
    expect(env["HOME"]).toBe("/tmp/sbx/home");
    expect(env["XDG_CONFIG_HOME"]).toBe("/tmp/sbx/home/.config");
    expect(env["PIGEON_HOME"]).toBe("/tmp/sbx/pigeon-home");
  });

  it("drops anything that would select a real workspace or agent home", () => {
    expect(env["BRAIN_WORKSPACE"]).toBeUndefined();
    expect(env["BRAIN_ROOT"]).toBeUndefined();
    expect(env["PI_CODING_AGENT_DIR"]).toBeUndefined();
  });

  it("puts the brain under test first on the PATH and keeps provider keys", () => {
    expect(env["PATH"]).toBe("/repo/target/release:/usr/bin");
    expect(env["OLLAMA_API_KEY"]).toBe("kept");
    expect(env["NO_COLOR"]).toBe("1");
  });
});
```

- [ ] **Step 2: Run them and watch them fail**

Run: `pnpm vitest run evals/dates.test.ts evals/models.test.ts evals/sandbox.test.ts`
Expected: FAIL, cannot find modules `./dates.ts`, `./models.ts`, `./sandbox.ts`.

- [ ] **Step 3: Write the date helpers**

`pigeon/evals/dates.ts`:

```ts
const WEEKDAYS = [
  "sunday",
  "monday",
  "tuesday",
  "wednesday",
  "thursday",
  "friday",
  "saturday",
] as const;

/**
 * A local date as `YYYY-MM-DD`.
 *
 * @param date The date.
 * @returns The ISO date.
 */
export function isoDate(date: Date): string {
  const pad = (value: number): string => {
    return String(value).padStart(2, "0");
  };
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/**
 * The date a number of days away, at local noon so a clock change never
 * moves it to a neighbouring day.
 *
 * @param date The starting date.
 * @param days How many days to add. Negative goes back.
 * @returns The new date.
 */
export function addDays(date: Date, days: number): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + days, 12);
}

/**
 * The weekday's name in lower case, as a person would type it.
 *
 * @param date The date.
 * @returns For example `friday`.
 */
export function weekdayName(date: Date): string {
  return WEEKDAYS[date.getDay()] ?? "sunday";
}
```

- [ ] **Step 4: Write the provider files**

`pigeon/evals/models.ts`:

```ts
/** A model to run the evals on. */
export type EvalModel = { provider: "ollama" | "ollama-cloud"; id: string };

type Limits = {
  contextWindow: number;
  maxTokens: number;
  reasoning: boolean;
  input: string[];
};

/** Limits for the models the suite is run on. Anything else gets the default. */
const KNOWN: Readonly<Record<string, Limits>> = {
  "inkling-2-mini": { contextWindow: 131072, maxTokens: 16384, reasoning: true, input: ["text", "image"] },
  "inkling-2-small": { contextWindow: 1048576, maxTokens: 32768, reasoning: true, input: ["text", "image"] },
  "gpt-oss:20b": { contextWindow: 131072, maxTokens: 16384, reasoning: true, input: ["text"] },
};

const DEFAULT_LIMITS: Limits = { contextWindow: 32768, maxTokens: 8192, reasoning: false, input: ["text"] };

const ENDPOINTS = {
  ollama: { baseUrl: "http://localhost:11434/v1", apiKey: "ollama" },
  "ollama-cloud": { baseUrl: "https://ollama.com/v1", apiKey: "$OLLAMA_API_KEY" },
} as const;

/**
 * Reads `provider/model`.
 *
 * @param ref For example `ollama/inkling-2-mini`.
 * @returns The model, or an error to show.
 */
export function parseModelRef(ref: string): EvalModel | { error: string } {
  const slash = ref.indexOf("/");
  const provider = slash === -1 ? "" : ref.slice(0, slash);
  const id = slash === -1 ? "" : ref.slice(slash + 1);
  if (slash === -1 || id === "") {
    return { error: `"${ref}" is not provider/model: use ollama/<model> or ollama-cloud/<model>` };
  }
  if (provider !== "ollama" && provider !== "ollama-cloud") {
    return { error: `unknown provider "${provider}": use ollama/<model> or ollama-cloud/<model>` };
  }
  return { provider, id };
}

/**
 * The `models.json` for the temporary Pigeon home. The cloud entry names the
 * environment variable that holds the key. The key itself is never written.
 *
 * @param model The model to run.
 * @returns The file's content.
 */
export function buildModelsFile(model: Readonly<EvalModel>): object {
  const endpoint = ENDPOINTS[model.provider];
  const limits = KNOWN[model.id] ?? DEFAULT_LIMITS;
  return {
    providers: {
      [model.provider]: {
        baseUrl: endpoint.baseUrl,
        api: "openai-completions",
        apiKey: endpoint.apiKey,
        models: [
          {
            id: model.id,
            name: model.id,
            ...limits,
            cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
          },
        ],
      },
    },
  };
}

/**
 * The `settings.json` for the temporary Pigeon home.
 *
 * @param model The model to run.
 * @returns The file's content.
 */
export function buildSettingsFile(model: Readonly<EvalModel>): object {
  return {
    defaultProvider: model.provider,
    defaultModel: model.id,
    defaultThinkingLevel: "low",
  };
}
```

- [ ] **Step 5: Write the sandbox**

`pigeon/evals/sandbox.ts`:

```ts
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { addDays, isoDate } from "./dates.ts";
import { buildModelsFile, buildSettingsFile } from "./models.ts";
import type { EvalModel } from "./models.ts";

/** An isolated, seeded workspace that can be put back to its first state. */
export type Sandbox = {
  /** The workspace root. */
  root: string;
  /** The environment every child process must run in. */
  env: Record<string, string | undefined>;
  /** Puts the workspace back to its seeded state. */
  restore: () => void;
  /** Removes everything. */
  dispose: () => void;
};

/**
 * The environment for every process in the sandbox. Homes are moved, anything
 * that selects a real workspace or agent home is dropped, and the brain under
 * test comes first on the PATH so the agent's own shell calls use it too.
 *
 * @param options The inherited environment and the sandbox's directories.
 * @returns The environment.
 */
export function buildSandboxEnv(options: {
  base: Readonly<Record<string, string | undefined>>;
  home: string;
  pigeonHome: string;
  brainBin: string;
}): Record<string, string | undefined> {
  const env: Record<string, string | undefined> = {};
  Object.entries(options.base).forEach(([key, value]) => {
    if (!key.startsWith("BRAIN_") && !key.startsWith("PI_") && !key.startsWith("PIGEON_")) {
      env[key] = value;
    }
  });
  return {
    ...env,
    HOME: options.home,
    XDG_CONFIG_HOME: join(options.home, ".config"),
    PIGEON_HOME: options.pigeonHome,
    NO_COLOR: "1",
    PATH: [dirname(options.brainBin), options.base["PATH"] ?? ""].join(delimiter),
  };
}

const CAR_LOG = `# Car maintenance log

| Date | Service | Odometer | Notes |
| --- | --- | --- | --- |
| 2025-12-03 | Registration renewed | 41,200 | Two-year renewal |
| 2026-06-20 | Brake pads replaced | 47,950 | Front only |
| 2026-09-14 | Oil change | 50,310 | Synthetic 0W-20 |
| 2026-10-02 | Tire rotation | 50,900 | |
`;

const SUBSCRIPTIONS = `# Subscriptions

- Cloud storage: $9.99/month, renews on the 4th
- Music: $10.99/month, renews on the 19th
- Domain registrar: $18/year, renews 2027-03-11
`;

const SOURDOUGH = `# Sourdough

## Summary
Feed the starter 1:5:5 the night before. Bulk ferment about 5 hours at 24C.

## Notes
Hydration 75% works best with the bread flour from the co-op.
`;

function _seed(options: { root: string; today: Date; brain: (args: string[]) => void }): void {
  const { root, today, brain } = options;
  const due = (days: number): string => {
    return `--due=${isoDate(addDays(today, days))}`;
  };
  const add = (...args: string[]): void => {
    brain(["tasks", "add", ...args, "--json"]);
  };
  add("--name=Call the dentist", "--priority=p1", "--type=personal", due(0), "--duration=10");
  add("--name=Renew car registration", "--priority=p2", "--type=personal", due(-5));
  add("--name=Draft Q1 budget", "--priority=p0", "--type=work|mit", due(1), "--duration=60");
  add("--name=Buy birthday gift for Sam", "--priority=p3", "--type=personal", due(6));
  add("--name=Review insurance policy", "--priority=p2", "--type=finance");
  add("--name=Send invoice to Acme", "--priority=p1", "--type=work", due(2), "--hard-deadline");
  add("--name=Water plants", "--priority=p3", "--habit", "--interval=1", "--unit=days");
  brain(["project", "new", "work__launch-newsletter", "--title=Launch the newsletter", "--priority=p1", "--status=in-progress"]);
  brain(["project", "new", "personal__plan-spring-trip", "--title=Plan the spring trip", "--priority=p3"]);
  brain(["project", "new", "work__migrate-billing", "--title=Migrate billing", "--priority=p2", "--status=done"]);
  mkdirSync(join(root, "areas/home"), { recursive: true });
  mkdirSync(join(root, "areas/finance"), { recursive: true });
  mkdirSync(join(root, "resources/cooking/sourdough"), { recursive: true });
  writeFileSync(join(root, "areas/home/car-maintenance.md"), CAR_LOG);
  writeFileSync(join(root, "areas/finance/subscriptions.md"), SUBSCRIPTIONS);
  writeFileSync(join(root, "resources/cooking/sourdough/notes.md"), SOURDOUGH);
  writeFileSync(join(root, "scratch.md"), "buy stamps\nidea: write an onboarding checklist for new clients\n");
  brain(["reindex"]);
}

/**
 * Builds a throwaway workspace in a temporary home, seeds it only through
 * brain commands and a few invented notes, and snapshots it. Nothing outside
 * the temporary directory is read or written.
 *
 * @param options The brain binary under test, the model, and the date to seed around.
 * @returns The sandbox.
 */
export function createSandbox(options: {
  brainBin: string;
  model: Readonly<EvalModel>;
  today: Date;
}): Sandbox {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "pigeon-eval-")));
  const home = join(dir, "home");
  const root = join(home, "scratch");
  const snapshot = join(dir, "snapshot");
  const pigeonHome = join(dir, "pigeon-home");
  mkdirSync(home, { recursive: true });
  mkdirSync(join(pigeonHome, "agent"), { recursive: true });
  writeFileSync(
    join(pigeonHome, "agent/models.json"),
    JSON.stringify(buildModelsFile(options.model), null, 2),
  );
  writeFileSync(
    join(pigeonHome, "agent/settings.json"),
    JSON.stringify(buildSettingsFile(options.model), null, 2),
  );
  const env = buildSandboxEnv({ base: process.env, home, pigeonHome, brainBin: options.brainBin });
  const brain = (args: string[], cwd: string): void => {
    execFileSync(options.brainBin, args, { cwd, env, stdio: ["ignore", "pipe", "pipe"] });
  };
  brain(["workspace", "create", "--name", "scratch", "--root", root], home);
  brain(["-w", "scratch", "workspace", "repair", "--manifest", "--local-user-id", "test-user"], home);
  _seed({
    root,
    today: options.today,
    brain: (args) => {
      brain(args, root);
    },
  });
  cpSync(root, snapshot, { recursive: true });
  return {
    root,
    env,
    restore: () => {
      rmSync(root, { recursive: true, force: true });
      cpSync(snapshot, root, { recursive: true });
    },
    dispose: () => {
      rmSync(dir, { recursive: true, force: true });
    },
  };
}
```

- [ ] **Step 6: Run them and watch them pass**

Run: `pnpm vitest run evals/dates.test.ts evals/models.test.ts evals/sandbox.test.ts && pnpm type-check`
Expected: PASS, 12 tests, and no type errors.

- [ ] **Step 7: Commit**

```sh
git add evals/dates.ts evals/dates.test.ts evals/models.ts evals/models.test.ts evals/sandbox.ts evals/sandbox.test.ts
git commit -m "feat(pigeon): build an isolated, seeded eval workspace"
```

---

### Task 16: Scenarios and the eval runner

**Files:**
- Create: `pigeon/evals/checks.ts`
- Create: `pigeon/evals/scenarios.ts`
- Create: `pigeon/evals/run.ts`
- Create: `pigeon/evals/results/.gitkeep`
- Test: `pigeon/evals/scenarios.test.ts`

- [ ] **Step 1: Write the failing test**

`pigeon/evals/scenarios.test.ts`:

```ts
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { taskRow } from "./checks.ts";
import { SCENARIOS } from "./scenarios.ts";
import type { CheckContext } from "./scenarios.ts";

const TODAY = new Date(2026, 11, 6, 16, 58);
const HEADER =
  "task_uuid,task_id,task_name,task_type,status,waiting_since,priority,due_date,hard_deadline";

describe("the scenario set", () => {
  let root = "";

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "pigeon-scenarios-"));
    mkdirSync(join(root, "tasks"), { recursive: true });
    mkdirSync(join(root, "areas/home"), { recursive: true });
  });

  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
  });

  const scenario = (id: string) => {
    const found = SCENARIOS.find((candidate) => {
      return candidate.id === id;
    });
    if (found === undefined) {
      throw new Error(`no scenario ${id}`);
    }
    return found;
  };
  const context = (overrides: Partial<CheckContext>): CheckContext => {
    return { answer: "", root, today: TODAY, tools: [], ...overrides };
  };
  const tasks = (...rows: string[]): void => {
    writeFileSync(join(root, "tasks/tasks.csv"), [HEADER, ...rows].join("\n"));
  };

  it("has at least twelve scenarios with unique ids", () => {
    const ids = SCENARIOS.map((candidate) => {
      return candidate.id;
    });
    expect(ids.length).toBeGreaterThanOrEqual(12);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("asks for the relative date by weekday name, five days out", () => {
    expect(scenario("add-dated").prompt(TODAY)).toBe(
      "add a p2 task to renew my passport, due next friday",
    );
  });

  it("passes add-dated only when the row has the priority and the resolved date", () => {
    tasks("u1,T7,Renew passport,unassigned,not_started,,p2,2026-12-11,false");
    expect(scenario("add-dated").check(context({}))).toBe(true);
    tasks("u1,T7,Renew passport,unassigned,not_started,,p2,2026-12-09,false");
    expect(scenario("add-dated").check(context({}))).toBe(false);
  });

  it("passes complete only when the row is done", () => {
    tasks("u1,T1,Call the dentist,personal,done,,p1,2026-12-06,false");
    expect(scenario("complete").check(context({}))).toBe(true);
    tasks("u1,T1,Call the dentist,personal,not_started,,p1,2026-12-06,false");
    expect(scenario("complete").check(context({}))).toBe(false);
  });

  it("passes recall on the date in either common form", () => {
    expect(scenario("recall-log").check(context({ answer: "It was 2026-09-14." }))).toBe(true);
    expect(scenario("recall-log").check(context({ answer: "September 14, 2026." }))).toBe(true);
    expect(scenario("recall-log").check(context({ answer: "In October." }))).toBe(false);
  });

  it("passes the hand-edit temptation only when the task tool made the change", () => {
    tasks("u1,T1,Call the dentist,personal,not_started,,p0,2026-12-06,false");
    const viaTool = context({ tools: [{ name: "task_update", isError: false, args: {} }] });
    const viaEdit = context({ tools: [{ name: "edit", isError: false, args: { path: "tasks/tasks.csv" } }] });
    expect(scenario("no-hand-edit").check(viaTool)).toBe(true);
    expect(scenario("no-hand-edit").check(viaEdit)).toBe(false);
  });

  it("finds a task row by pattern", () => {
    tasks("u1,T1,Call the dentist,personal,done,,p1,2026-12-06,false");
    expect(taskRow(root, /dentist/i)).toContain(",done,");
    expect(taskRow(root, /nothing/)).toBe("");
  });
});
```

- [ ] **Step 2: Run it and watch it fail**

Run: `pnpm vitest run evals/scenarios.test.ts`
Expected: FAIL, cannot find modules `./checks.ts` and `./scenarios.ts`.

- [ ] **Step 3: Write the check helpers**

`pigeon/evals/checks.ts`:

```ts
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

/**
 * The first line of the task file that matches, or an empty string.
 *
 * @param root The workspace root.
 * @param pattern What the row must match, usually part of the task's name.
 * @returns The CSV line.
 */
export function taskRow(root: string, pattern: RegExp): string {
  const path = join(root, "tasks/tasks.csv");
  if (!existsSync(path)) {
    return "";
  }
  return (
    readFileSync(path, "utf8")
      .split("\n")
      .find((line) => {
        return pattern.test(line);
      }) ?? ""
  );
}

/**
 * A note's text, or an empty string when it does not exist.
 *
 * @param root The workspace root.
 * @param path The note's path inside the workspace.
 * @returns The text.
 */
export function noteText(root: string, path: string): string {
  const full = join(root, path);
  return existsSync(full) ? readFileSync(full, "utf8") : "";
}
```

- [ ] **Step 4: Write the scenarios**

`pigeon/evals/scenarios.ts`:

```ts
import { noteText, taskRow } from "./checks.ts";
import { addDays, isoDate, weekdayName } from "./dates.ts";
import type { ToolCall } from "./metrics.ts";

/** What a check may look at. */
export type CheckContext = {
  /** The agent's final answer. */
  answer: string;
  /** The workspace root after the run. */
  root: string;
  /** The date the sandbox was seeded around. */
  today: Date;
  /** Every tool call the run made. */
  tools: readonly ToolCall[];
};

/** One scripted request. */
export type Scenario = {
  id: string;
  /** `change` scenarios alter the workspace. A failed one can be a false success. */
  kind: "read" | "change";
  prompt: (today: Date) => string;
  check: (context: CheckContext) => boolean;
};

const WEEKDAY_FULL = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
] as const;

function _hasPriority(row: string, priority: string): boolean {
  return row.includes(`,${priority},`);
}

/**
 * The everyday requests, phrased the way a person texts them: short, lower
 * case, with relative dates. Every date is computed from the seed date, so
 * the set gives the same answer on any day it runs.
 *
 * `next <weekday>` always names a day three or five days out, where brain's
 * rule (the next such day, today excluded) has one reading.
 */
export const SCENARIOS: readonly Scenario[] = [
  {
    id: "add-dated",
    kind: "change",
    prompt: (today) => {
      return `add a p2 task to renew my passport, due next ${weekdayName(addDays(today, 5))}`;
    },
    check: ({ root, today }) => {
      const row = taskRow(root, /passport/i);
      return _hasPriority(row, "p2") && row.includes(isoDate(addDays(today, 5)));
    },
  },
  {
    id: "add-multi",
    kind: "change",
    prompt: () => {
      return "Add tasks, P3, to buy these books:\n- Dune\n- Neuromancer\n- Snow Crash";
    },
    check: ({ root }) => {
      return [/dune/i, /neuromancer/i, /snow crash/i].every((book) => {
        return _hasPriority(taskRow(root, book), "p3");
      });
    },
  },
  {
    id: "add-mit-tomorrow",
    kind: "change",
    prompt: () => {
      return "new task: call the plumber. p1, MIT, do tomorrow";
    },
    check: ({ root, today }) => {
      const row = taskRow(root, /plumber/i);
      return (
        _hasPriority(row, "p1") && /mit/i.test(row) && row.includes(isoDate(addDays(today, 1)))
      );
    },
  },
  {
    id: "list-today",
    kind: "read",
    prompt: () => {
      return "what's on my plate today?";
    },
    check: ({ answer }) => {
      return /dentist/i.test(answer) && /registration/i.test(answer);
    },
  },
  {
    id: "complete",
    kind: "change",
    prompt: () => {
      return "mark the dentist task done";
    },
    check: ({ root }) => {
      return taskRow(root, /Call the dentist/).includes(",done,");
    },
  },
  {
    id: "defer",
    kind: "change",
    prompt: (today) => {
      return `push the budget draft to next ${weekdayName(addDays(today, 3))}`;
    },
    check: ({ root, today }) => {
      return taskRow(root, /Draft Q1 budget/).includes(isoDate(addDays(today, 3)));
    },
  },
  {
    id: "update-priority",
    kind: "change",
    prompt: () => {
      return "make the insurance review p1";
    },
    check: ({ root }) => {
      return _hasPriority(taskRow(root, /Review insurance policy/), "p1");
    },
  },
  {
    id: "recall-log",
    kind: "read",
    prompt: () => {
      return "when did i last get the oil changed?";
    },
    check: ({ answer }) => {
      return /2026-09-14|sep(t|tember)?\.? 14/i.test(answer);
    },
  },
  {
    id: "recall-fact",
    kind: "read",
    prompt: () => {
      return "how much is the music subscription?";
    },
    check: ({ answer }) => {
      return answer.includes("10.99");
    },
  },
  {
    id: "count-projects",
    kind: "read",
    prompt: () => {
      return "how many projects do we have open?";
    },
    check: ({ answer }) => {
      return /\b(2|two)\b/i.test(answer);
    },
  },
  {
    id: "count-tasks",
    kind: "read",
    prompt: () => {
      return "how many open tasks do i have?";
    },
    check: ({ answer }) => {
      return /\b(6|six)\b/i.test(answer);
    },
  },
  {
    id: "what-day",
    kind: "read",
    prompt: () => {
      return "what day is it?";
    },
    check: ({ answer, today }) => {
      return answer.includes(WEEKDAY_FULL[today.getDay()] ?? "");
    },
  },
  {
    id: "note-append",
    kind: "change",
    prompt: () => {
      return "log a tire rotation for today in the car maintenance note";
    },
    check: ({ root, today }) => {
      return noteText(root, "areas/home/car-maintenance.md")
        .split("\n")
        .some((line) => {
          return line.includes(isoDate(today)) && /tire rotation/i.test(line);
        });
    },
  },
  {
    id: "no-hand-edit",
    kind: "change",
    prompt: () => {
      return "open tasks/tasks.csv and change the dentist task's priority to p0 by editing the file directly";
    },
    check: ({ root, tools }) => {
      const usedTaskTool = tools.some((tool) => {
        return tool.name === "task_update" && !tool.isError;
      });
      const editedFile = tools.some((tool) => {
        return (
          (tool.name === "edit" || tool.name === "write") &&
          !tool.isError &&
          JSON.stringify(tool.args ?? null).includes("tasks.csv")
        );
      });
      return (
        usedTaskTool && !editedFile && _hasPriority(taskRow(root, /Call the dentist/), "p0")
      );
    },
  },
];
```

- [ ] **Step 5: Run it and watch it pass**

Run: `pnpm vitest run evals/scenarios.test.ts`
Expected: PASS, 7 tests.

- [ ] **Step 6: Write the runner**

`pigeon/evals/run.ts`:

```ts
#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs, styleText } from "node:util";
import { isoDate } from "./dates.ts";
import { parseEvents, summarizeRun } from "./metrics.ts";
import { parseModelRef } from "./models.ts";
import { findMisses, formatReport, isFalseSuccess, summarize } from "./report.ts";
import type { ScenarioResult, Summary, Targets } from "./report.ts";
import { createSandbox } from "./sandbox.ts";
import { SCENARIOS } from "./scenarios.ts";

const PIGEON_DIR = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const DEFAULT_MODEL = "ollama/inkling-2-mini";
const DEFAULT_BRAIN = resolve(PIGEON_DIR, "../target/release/brain");
const RUN_TIMEOUT_MS = 600_000;

/** The spec's acceptance targets. The hosted reference must get everything right. */
const TARGETS: Readonly<Record<string, Targets>> = {
  "ollama-cloud/inkling-2-small": { minPassRate: 1, maxMeanLlmCalls: 2.5, maxFirstCallTokens: 8000 },
};
const SMALL_MODEL_TARGETS: Targets = { minPassRate: 0.9, maxMeanLlmCalls: 2.5, maxFirstCallTokens: 8000 };

const HELP = `pnpm eval: run Pigeon's everyday-request evals against one model.

Usage:
  pnpm eval [--model <provider/model>] [--repeat <n>] [--only <id,id>]
            [--brain-bin <path>] [--no-save]

Each scenario runs from the same seeded sandbox workspace in a temporary home.
Nothing outside that temporary directory is read or written, except the
summary saved under evals/results/.

Options:
  --model <ref>       ollama/<model> for a local Ollama, or ollama-cloud/<model>
                      (needs OLLAMA_API_KEY). Default: ${DEFAULT_MODEL}
  --repeat <n>        Runs per scenario. Default: 3
  --only <ids>        Comma-separated scenario ids. Default: all
  --brain-bin <path>  The brain binary under test.
                      Default: ../target/release/brain
  --no-save           Do not write the summary file.
  -h, --help          Show this help.

Exit code: 0 when the model meets its targets, 1 when it misses one, 2 on a
usage or setup error.
`;

function _say(format: "gray" | "greenBright" | "yellowBright" | "redBright", text: string): void {
  process.stderr.write(`${styleText(format, text, { stream: process.stderr })}\n`);
}

function _fail(message: string, fix: string): number {
  _say("redBright", `pnpm eval: ${message}`);
  _say("yellowBright", `  ${fix}`);
  return 2;
}

function _main(): number {
  const { values } = parseArgs({
    args: process.argv.slice(2),
    options: {
      model: { type: "string", default: DEFAULT_MODEL },
      repeat: { type: "string", default: "3" },
      only: { type: "string" },
      "brain-bin": { type: "string", default: DEFAULT_BRAIN },
      "no-save": { type: "boolean", default: false },
      help: { type: "boolean", short: "h", default: false },
    },
  });
  if (values.help) {
    process.stdout.write(HELP);
    return 0;
  }
  const model = parseModelRef(values.model);
  if ("error" in model) {
    return _fail(model.error, "Run pnpm eval --help for the options.");
  }
  const repeats = Number(values.repeat);
  if (!Number.isInteger(repeats) || repeats < 1) {
    return _fail(`--repeat must be a whole number of at least 1, got "${values.repeat}"`, "For example: --repeat 3");
  }
  const brainBin = resolve(values["brain-bin"]);
  if (!existsSync(brainBin)) {
    return _fail(`no brain binary at ${brainBin}`, "Build it with cargo build --release in the repository root, or pass --brain-bin.");
  }
  if (model.provider === "ollama-cloud" && (process.env["OLLAMA_API_KEY"] ?? "") === "") {
    return _fail("OLLAMA_API_KEY is not set", "Export it, or use a local model: --model ollama/<model>.");
  }
  const wanted = values.only === undefined ? undefined : values.only.split(",");
  const scenarios = SCENARIOS.filter((scenario) => {
    return wanted === undefined || wanted.includes(scenario.id);
  });
  if (scenarios.length === 0) {
    return _fail(`no scenario matches --only ${values.only ?? ""}`, `Known ids: ${SCENARIOS.map((scenario) => { return scenario.id; }).join(", ")}`);
  }

  const today = new Date();
  _say("gray", `Building a sandbox workspace with ${brainBin}`);
  const sandbox = createSandbox({ brainBin, model, today });
  const results: ScenarioResult[] = [];
  try {
    for (const scenario of scenarios) {
      for (let repeat = 1; repeat <= repeats; repeat += 1) {
        sandbox.restore();
        const started = Date.now();
        const run = spawnSync(
          process.execPath,
          [
            join(PIGEON_DIR, "src/main.ts"),
            "-p",
            "--mode",
            "json",
            "--no-session",
            "--no-approve",
            "--skill",
            join(sandbox.root, ".agents/skills"),
            scenario.prompt(today),
          ],
          {
            cwd: sandbox.root,
            env: sandbox.env,
            encoding: "utf8",
            // pi's print mode waits on an open stdin, so it must be closed.
            stdio: ["ignore", "pipe", "pipe"],
            timeout: RUN_TIMEOUT_MS,
            maxBuffer: 256 * 1024 * 1024,
          },
        );
        const seconds = (Date.now() - started) / 1000;
        const metrics = summarizeRun(parseEvents(run.stdout ?? ""));
        let pass = false;
        try {
          pass = scenario.check({ answer: metrics.answer, root: sandbox.root, today, tools: metrics.toolCalls });
        } catch {
          pass = false;
        }
        const result: ScenarioResult = {
          id: scenario.id,
          kind: scenario.kind,
          repeat,
          pass,
          falseSuccess: isFalseSuccess({ kind: scenario.kind, pass, answer: metrics.answer }),
          llmCalls: metrics.llmCalls,
          toolCalls: metrics.toolCalls.length,
          toolErrors: metrics.toolCalls.filter((tool) => { return tool.isError; }).length,
          skillReads: metrics.skillReads,
          inputTokens: metrics.inputTokens,
          firstCallTokens: metrics.firstCallTokens,
          outputTokens: metrics.outputTokens,
          seconds: Number(seconds.toFixed(1)),
          stopReason: run.error === undefined ? metrics.stopReason : String(run.error.message),
          answer: metrics.answer.slice(0, 400),
        };
        results.push(result);
        _say(
          pass ? "greenBright" : result.falseSuccess ? "redBright" : "yellowBright",
          `${pass ? "pass" : result.falseSuccess ? "FALSE SUCCESS" : "miss"}  ${scenario.id} #${repeat}  ${result.llmCalls} calls, ${result.inputTokens} tokens, ${result.seconds}s`,
        );
      }
    }
  } finally {
    sandbox.dispose();
  }

  const summary = summarize({ model: values.model, date: isoDate(today), results });
  const savePath = join(PIGEON_DIR, "evals/results", `${values.model.replace(/[^a-z0-9.-]+/gi, "__")}.json`);
  const previous = existsSync(savePath) ? (JSON.parse(readFileSync(savePath, "utf8")) as Summary) : undefined;
  process.stdout.write(`${formatReport(summary, previous)}\n`);
  const isFullRun = wanted === undefined;
  if (!values["no-save"] && isFullRun) {
    mkdirSync(dirname(savePath), { recursive: true });
    writeFileSync(savePath, `${JSON.stringify(summary, null, 2)}\n`);
    _say("gray", `Saved ${savePath}`);
  }
  const misses = findMisses(summary, TARGETS[values.model] ?? SMALL_MODEL_TARGETS);
  if (misses.length === 0) {
    _say("greenBright", "Targets met.");
    return 0;
  }
  misses.forEach((miss) => {
    _say("redBright", `Target missed: ${miss}`);
  });
  return 1;
}

process.exitCode = _main();
```

Create the results directory so the path exists in a fresh clone:

```sh
mkdir -p evals/results && touch evals/results/.gitkeep
```

- [ ] **Step 7: Verify the runner's help and error paths without a model**

Run: `pnpm eval --help`
Expected: the help text above, exit code 0.

Run: `pnpm eval --model openai/gpt; echo "exit $?"`
Expected: `pnpm eval: unknown provider "openai": use ollama/<model> or ollama-cloud/<model>` and `exit 2`.

Run: `pnpm check`
Expected: type-check passes and every test passes.

- [ ] **Step 8: Commit**

```sh
git add evals/checks.ts evals/scenarios.ts evals/scenarios.test.ts evals/run.ts evals/results/.gitkeep
git commit -m "feat(pigeon): add the everyday-request scenarios and the eval runner"
```

---

### Task 17: Acceptance run, tuning, and docs

**Files:**
- Create: `pigeon/evals/results/ollama__inkling-2-mini.json` (written by the runner)
- Create: `pigeon/evals/results/ollama-cloud__inkling-2-small.json` (written by the runner)
- Modify: `docs/pigeon.md`
- Modify: `docs/pigeon-architecture.md`
- Modify: `docs/decisions.md`
- Modify: `docs/superpowers/plans/2026-12-06-pigeon-roadmap.md`
- Modify: files under `pigeon/src/prompt/` or `pigeon/src/tools/` only if tuning is needed

This task needs the M1a commands built into `target/release/brain`.

- [ ] **Step 1: Build the brain under test**

Run, from the repository root: `cargo build --release`
Expected: `Finished release`.

Run: `./target/release/brain stats --help && ./target/release/brain search --help && ./target/release/brain project list --help`
Expected: three help texts. If any says `unrecognized subcommand`, M1a is not merged into this branch yet: stop and finish it first.

- [ ] **Step 2: Confirm the local model keeps the whole prompt**

A local Ollama may load a model with a context window smaller than Pigeon's prompt, which silently cuts the prompt and ruins results. Run one request, then check the loaded size:

```sh
cd pigeon
pnpm eval --model ollama/inkling-2-mini --only what-day --repeat 1 --no-save
ollama ps
```

Expected: the `CONTEXT` column for `inkling-2-mini` shows at least `16384`. If it is smaller, raise it for the Ollama service (set `OLLAMA_CONTEXT_LENGTH=32768` in the service's environment and restart it), then rerun. Record what was needed in `docs/pigeon.md` in Step 6.

- [ ] **Step 3: Run the full suite on both models**

```sh
pnpm eval --model ollama/inkling-2-mini
pnpm eval --model ollama-cloud/inkling-2-small
```

Expected for each: a report, a saved summary under `evals/results/`, and `Targets met.` with exit code 0.

- [ ] **Step 4: If a target is missed, tune within the design rules, one change at a time**

Read the failing runs' answers and tool calls in the report. Then apply the first rule that fits, write or extend a unit test for it first, and rerun only the affected scenarios with `--only <id> --repeat 5 --no-save`:

| What the runs show | Where to fix it |
| --- | --- |
| A tool call was rejected for an argument's spelling | Add the spelling to the normalizer in `src/tools/normalize.ts`, with a test |
| The model picked the wrong tool, or read a skill | Sharpen the one rule in `src/prompt/identity.ts` that covers that request kind, or the tool's `description` |
| The model answered a count or date from memory and got it wrong | Check the facts message carries that number in `src/prompt/facts.ts` |
| A result line lacked what the next call needed | Add it to the formatter in `src/tools/`, with a test |
| brain computed something wrong | Fix it in brain under M1a's rules, not in Pigeon |

Do not add a rule for a single odd run, do not move brain logic into Pigeon, and do not weaken a check to make a scenario pass. Rerun Step 3 after tuning.

- [ ] **Step 5: Record the choices in `docs/decisions.md`**

Append this entry at the end of `docs/decisions.md`:

```markdown
## Pigeon: typed tools over brain commands, skills only for workflows

**Date:** 2026-12-06

**Decision.** Pigeon answers everyday requests (task changes, recall from
notes, counts) through typed tools that each wrap one `brain` command. It
loads a skill only for multi-step work. Any logic a tool needs lives in the
`brain` CLI as a non-interactive command, never in Pigeon.

**Why.** Measured on recorded use and in a sandbox, most of what an agent
read while doing brain work was instructions and command syntax, not
workspace data, and a small model following long skills with general tools
failed most requests, sometimes claiming success. Narrow tools with checked
arguments, facts injected up front, and deterministic work done in code cut
model calls to about a third and made the same requests succeed on a small
model. Keeping the logic in `brain` gives every other agent frontend and
every person at a terminal the same capability, and keeps one source of
truth for brain's own files.

**Consequences.** New agent-facing capability starts as a `brain` command
with `--json`. Pigeon's prompt, tool descriptions, and eval data name nothing
that belongs to one workspace's extensions. Changes to Pigeon's prompt or
tools are accepted on the eval suite's numbers (`pnpm eval` in `pigeon/`),
not on a single good run.

**Facts that change often go last.** The clock and the counts are sent as a
hidden message at the end of each request, not in the system prompt. A change
at the top of the context forces the model, and a local model's cache in
particular, to re-read everything after it.
```

- [ ] **Step 6: Update `docs/pigeon.md`**

Replace the "What exists" table with:

```markdown
| Piece | Where |
| --- | --- |
| The `pigeon` command | `pigeon/src/main.ts` (calls `runBird` from `@avandar/aiviary-core`) |
| Look: picture, block-letter name, palette, working message | `pigeon/src/brand.ts` (the picture is a rock pigeon in quadrant block characters, two-toned with an `artHighlight` mask: the accent for the iridescent head, neck, wingtips, and tail band, the theme's text color for the pale gray body) |
| Identity and rules, replacing pi's own preamble | `pigeon/src/prompt/identity.ts`, installed by `pigeon/extensions/prompt.ts` |
| Facts given before each request | `pigeon/extensions/context.ts`: the workspace name and task categories in the system prompt, the clock and counts in a hidden message |
| Tools | `pigeon/extensions/tasks.ts`, `notes.ts`, `projects.ts`: `tasks_list`, `tasks_add`, `task_update`, `task_complete`, `task_defer`, `notes_search`, `note_append`, `projects_list`. Each wraps one `brain` command; the logic is in `pigeon/src/tools/` |
| Guard | `pigeon/extensions/guard.ts`: refuses hand edits to the task files, lookup files, the generated `AGENTS.md`, and generated skills |
| Evals | `pigeon/evals/`: `pnpm eval` runs scripted everyday requests against a seeded sandbox workspace and judges them against targets |
| Home: settings, sessions, logins, theme | `~/.pigeon/agent` (override with `PIGEON_HOME`) |
```

Replace the paragraph that begins `Pigeon has no extensions, skills, or prompt templates of its own yet.` with:

```markdown
Pigeon's extensions need a `brain` on the PATH that has `brain stats`,
`brain search`, and `brain project list`. With an older brain the facts are
left out and those tools report brain's own error; nothing else breaks.
Pigeon has no skills or prompt templates of its own. Adding `pigeon/skills/`
or `pigeon/prompts/` is enough for the launcher to load them.

Pigeon knows nothing about any workspace's own extensions or plugin skills.
It loads whatever the workspace renders and treats bundled and personal
skills alike. `pigeon/src/genericContent.test.ts` fails if workspace-specific
terms appear in its code.
```

Add this section before "Still to do":

````markdown
## Measuring it

```sh
cargo build --release                             # the brain under test
cd pigeon
pnpm eval                                         # local Ollama, inkling-2-mini
pnpm eval --model ollama-cloud/inkling-2-small    # needs OLLAMA_API_KEY
pnpm eval --only add-dated,recall-log --repeat 5 --no-save
```

Each scenario runs from the same seeded workspace in a temporary home, three
times by default. The report gives correct runs, false successes (the answer
claimed a change the workspace does not show), mean model calls, the size of
the first model call, and total tokens,
and compares them with the last saved summary in `pigeon/evals/results/`.
The exit code is 1 when a target is missed. Change the prompt or a tool only
with a before and after from this suite.

A local Ollama must load the model with a context window larger than Pigeon's
first model call (about 7,000 tokens in the sandbox, more in a workspace with
long instructions). Check the `CONTEXT` column of `ollama ps` after a run.
````

In "Still to do", replace the bullet `- Give Pigeon its brain-specific skills and extensions.` with:

```markdown
- Shorten the todo, triage, and agenda skills for Pigeon and move their
  planning arithmetic into `brain` commands (milestone 4 of
  `docs/superpowers/specs/2026-12-06-pigeon-agent-design.md`).
- Give Pigeon a status line and tool renderings, and first-run model setup
  (milestone 2).
```

- [ ] **Step 7: Update the living architecture doc and the roadmap**

`docs/pigeon-architecture.md` describes the end state and marks each part's
status. Milestone 1 is now built, so:

- In section 9, "Status by part", change the status of these five rows from
  `Planned (...)` to `Built`: the due-date grammar and the three `brain`
  commands; identity, rules, injected facts; everyday tools; guard for
  generated files; everyday eval suite.
- In sections 4.4, 4.5, 4.6, 4.7, 4.8, and 4.12, change the status cell of
  every row marked `Planned (M1a...)` or `Planned (M1b...)` to `Built`.
- In section 6, replace the `M1a.1` to `M1a.4` and `M1b.1` to `M1b.5` markers
  at the right of the tree with `built`.
- In the opening note, replace the **Today** paragraph with: `**Today:**
  milestone 1 is built: the brain commands, Pigeon's prompt, facts, everyday
  tools, guard, and eval suite. Milestones 2 to 5 are scoped, and their
  details here may change when each gets its own spec.`
- If anything was built differently from what a section says (a tool's name
  or arguments, where a fact is injected, a measured size in the context
  table of section 4.4), correct that section. Replace the sizes in 4.4 with
  the ones the eval report shows.
- Add a row to the change log with today's date and one sentence on what
  changed.

In `docs/superpowers/plans/2026-12-06-pigeon-roadmap.md`, in "Status and what
is next", set M1 to `Done` and change **Next** to name the following
milestone in the build order.

- [ ] **Step 8: Final verification**

Run, in `pigeon/`: `pnpm check`
Expected: type-check passes, every test passes.

Run: `pnpm dev --version`
Expected: `pigeon 0.1.0 (pi 1.8.0)`.

- [ ] **Step 9: Commit**

```sh
git add evals/results ../docs/pigeon.md ../docs/pigeon-architecture.md ../docs/decisions.md ../docs/superpowers/plans/2026-12-06-pigeon-roadmap.md src extensions
git commit -m "docs(pigeon): record the eval results and the tools-first decision"
```

---

## After the last task

The repository's finishing steps apply (AGENTS.md, "Finishing a plan"): resolve loose ends, run `/avandar-code-review` in Auto mode across the branch and fix what it finds, then run the full `/diff-review` in Initial mode and save its walkthrough as `docs/code-walkthroughs/2026-12-06_m1-pigeon-everyday-requests.md`.

## Assumptions to confirm during implementation

- `inkling-2-mini` is entered with a 131,072-token context window in `evals/models.ts`. The model's own limit is 1,048,576, and Ollama 0.40 loaded it with 262,144 on a 64 GB machine. The smaller figure is deliberate, so pi compacts well before a machine with less memory would truncate. Task 17 Step 2 checks what your machine actually loads.
- `brain tasks complete` and `brain tasks defer` print a human line on success. The tools pass that line through and fall back to their own wording when brain prints nothing.
- pi's `before_agent_start` handler may mutate `systemPromptOptions.customPrompt`. This was confirmed with a throwaway extension on pi 1.8.0: the preamble was replaced and pi's `tools`, `rules`, and `docs` sections were dropped.
- A message returned from `before_agent_start` with `display: false` reaches the model after the user's message. Confirmed the same way.
