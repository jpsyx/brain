import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { BrainRunner } from "../../brain/runBrain/runBrain.ts";
import { appendNote, getNotePathsFromPath, searchNotes } from "./notes.ts";

function _runnerReturning(stdout: string, code = 0) {
  const calls: string[][] = [];
  const run: BrainRunner = async (args) => {
    calls.push([...args]);
    return { stdout, stderr: code === 0 ? "" : stdout, code };
  };
  return { run, calls };
}

describe("searchNotes", () => {
  it("searches with each word as a term and prints path, line, and text", async () => {
    const { run, calls } = _runnerReturning(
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
    const text = await searchNotes({ run, params: { query: "  oil   change " } });
    expect(calls).toEqual([["search", "--json", "--limit=20", "--", "oil", "change"]]);
    expect(text).toBe(
      "areas/home/car-maintenance.md:7: | 2026-09-14 | Oil change |\n" +
        "resources/cars/oil-change-intervals/notes.md (the file name matches)",
    );
  });

  it("says how to continue when there are more hits than shown", async () => {
    const { run } = _runnerReturning(
      JSON.stringify({
        query: "a",
        total: 40,
        truncated: true,
        hits: [{ path: "areas/a.md", line: 1, text: "a", bucket: "areas" }],
      }),
    );
    expect(await searchNotes({ run, params: { query: "a", limit: 1 } })).toBe(
      "areas/a.md:1: a\n(Showing 1 of 40. Add a word to narrow it.)",
    );
  });

  it("suggests a different query when nothing matches", async () => {
    const { run } = _runnerReturning('{"query":"zzz","total":0,"truncated":false,"hits":[]}');
    expect(await searchNotes({ run, params: { query: "zzz" } })).toBe(
      'No note mentions "zzz". Try fewer or different words.',
    );
  });

  it("refuses an empty query before running brain", async () => {
    const { run, calls } = _runnerReturning("");
    await expect(searchNotes({ run, params: { query: "   " } })).rejects.toThrow("one to three words");
    expect(calls).toEqual([]);
  });

  it("throws brain's message when search fails", async () => {
    const { run } = _runnerReturning("unrecognized subcommand 'search'", 2);
    await expect(searchNotes({ run, params: { query: "x" } })).rejects.toThrow("unrecognized subcommand");
  });
});

describe("searchNotes hardening", () => {
  const empty = '{"query":"a","total":0,"truncated":false,"hits":[]}';

  it("keeps flag-like words after the separator", async () => {
    const { run, calls } = _runnerReturning(empty);
    await searchNotes({ run, params: { query: "--json -x" } });
    expect(calls).toEqual([["search", "--json", "--limit=20", "--", "--json", "-x"]]);
  });

  it("clamps the limit to a whole number between 1 and 50", async () => {
    const seen: string[] = [];
    const { run, calls } = _runnerReturning(empty);
    for (const limit of [2.9, 0, -3, 500, Number.NaN, Number.POSITIVE_INFINITY]) {
      await searchNotes({ run, params: { query: "a", limit } });
      seen.push(calls[calls.length - 1]![2]!);
    }
    expect(seen).toEqual(["--limit=2", "--limit=1", "--limit=1", "--limit=50", "--limit=20", "--limit=50"]);
  });

  it("names an unreadable reply instead of printing an empty message", async () => {
    const { run } = _runnerReturning("not json");
    await expect(searchNotes({ run, params: { query: "a" } })).rejects.toThrow("could not be read");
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
      "No note at areas/home/missing.md. Find it with search_notes, or create a new note with the write tool.",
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
      "append_note only writes inside the workspace",
    );
  });

  it("refuses empty text", async () => {
    writeFileSync(join(root, "areas/home/car.md"), "x\n");
    await expect(appendNote({ root, path: "areas/home/car.md", text: "  " })).rejects.toThrow(
      "Give the text to append",
    );
  });
});

describe("appendNote safety", () => {
  let root = "";
  let outside = "";

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "pigeon-notes-"));
    outside = mkdtempSync(join(tmpdir(), "pigeon-outside-"));
    mkdirSync(join(root, "areas"), { recursive: true });
    mkdirSync(join(root, "tasks"), { recursive: true });
  });

  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
    rmSync(outside, { recursive: true, force: true });
  });

  it("refuses a symlink that leaves the workspace", async () => {
    writeFileSync(join(outside, "secret.md"), "keep\n");
    symlinkSync(join(outside, "secret.md"), join(root, "areas/link.md"));
    await expect(appendNote({ root, path: "areas/link.md", text: "x" })).rejects.toThrow();
    expect(readFileSync(join(outside, "secret.md"), "utf8")).toBe("keep\n");
  });

  it("refuses a symlink that points at a protected file", async () => {
    writeFileSync(join(root, "tasks/tasks.csv"), "task_id\n");
    symlinkSync(join(root, "tasks/tasks.csv"), join(root, "areas/t.md"));
    await expect(appendNote({ root, path: "areas/t.md", text: "T9" })).rejects.toThrow();
    expect(readFileSync(join(root, "tasks/tasks.csv"), "utf8")).toBe("task_id\n");
  });

  it("refuses a protected file reached through a symlinked parent", async () => {
    writeFileSync(join(root, "tasks/tasks.csv"), "task_id\n");
    symlinkSync(join(root, "tasks"), join(root, "areas/via"));
    await expect(appendNote({ root, path: "areas/via/tasks.csv", text: "T9" })).rejects.toThrow();
    expect(readFileSync(join(root, "tasks/tasks.csv"), "utf8")).toBe("task_id\n");
  });

  it("refuses a symlinked parent directory that leaves the workspace", async () => {
    writeFileSync(join(outside, "n.md"), "keep\n");
    symlinkSync(outside, join(root, "areas/out"));
    await expect(appendNote({ root, path: "areas/out/n.md", text: "x" })).rejects.toThrow(
      "only writes inside the workspace",
    );
    expect(readFileSync(join(outside, "n.md"), "utf8")).toBe("keep\n");
  });

  it("refuses a symlinked parent that points at a hidden folder inside the workspace", async () => {
    mkdirSync(join(root, ".private"));
    writeFileSync(join(root, ".private/n.md"), "keep\n");
    symlinkSync(join(root, ".private"), join(root, "areas/pv"));
    await expect(appendNote({ root, path: "areas/pv/n.md", text: "x" })).rejects.toThrow("hidden");
    expect(readFileSync(join(root, ".private/n.md"), "utf8")).toBe("keep\n");
  });

  it("still allows a symlink that stays inside and is an ordinary note", async () => {
    writeFileSync(join(root, "areas/real.md"), "a\n");
    symlinkSync(join(root, "areas/real.md"), join(root, "areas/alias.md"));
    await expect(appendNote({ root, path: "areas/alias.md", text: "x" })).rejects.toThrow(
      "symbolic link",
    );
  });

  it.each([
    [".env", "hidden"],
    ["areas/data.json", "Only .md and .txt"],
    ["areas/pic.png", "Only .md and .txt"],
    ["areas/noext", "Only .md and .txt"],
    [".git/config", "hidden folder"],
    [".config/a/b.json", "hidden folder"],
    [".claude/notes.md", "hidden folder"],
    ["areas/.hidden/n.md", "hidden folder"],
  ])("refuses %s", async (path, message) => {
    mkdirSync(join(root, dirname(path)), { recursive: true });
    writeFileSync(join(root, path), "x\n");
    await expect(appendNote({ root, path, text: "y" })).rejects.toThrow(message);
    expect(readFileSync(join(root, path), "utf8")).toBe("x\n");
  });

  it("appends to a .txt note", async () => {
    writeFileSync(join(root, "areas/a.txt"), "x\n");
    await appendNote({ root, path: "areas/a.txt", text: "y" });
    expect(readFileSync(join(root, "areas/a.txt"), "utf8")).toBe("x\ny\n");
  });

  it("accepts a name that merely starts with two dots", async () => {
    writeFileSync(join(root, "..ideas.md"), "x\n");
    await appendNote({ root, path: "..ideas.md", text: "y" });
    expect(readFileSync(join(root, "..ideas.md"), "utf8")).toBe("x\ny\n");
  });

  it("refuses an absolute path outside the workspace", async () => {
    writeFileSync(join(outside, "n.md"), "keep\n");
    await expect(appendNote({ root, path: join(outside, "n.md"), text: "x" })).rejects.toThrow(
      "only writes inside the workspace",
    );
  });

  it("accepts an absolute path inside the workspace", async () => {
    writeFileSync(join(root, "areas/a.md"), "x\n");
    await appendNote({ root, path: join(root, "areas/a.md"), text: "y" });
    expect(readFileSync(join(root, "areas/a.md"), "utf8")).toBe("x\ny\n");
  });

  it("refuses a directory target", async () => {
    mkdirSync(join(root, "areas/dir.md"));
    await expect(appendNote({ root, path: "areas/dir.md", text: "x" })).rejects.toThrow("No note at");
  });

  it("keeps CRLF files consistent", async () => {
    writeFileSync(join(root, "areas/w.md"), "a\r\nb");
    await appendNote({ root, path: "areas/w.md", text: "c\nd" });
    expect(readFileSync(join(root, "areas/w.md"), "utf8")).toBe("a\r\nb\r\nc\r\nd\r\n");
  });

  it("keeps trailing spaces on the last line (Markdown hard break)", async () => {
    writeFileSync(join(root, "areas/h.md"), "a\n");
    await appendNote({ root, path: "areas/h.md", text: "line  " });
    expect(readFileSync(join(root, "areas/h.md"), "utf8")).toBe("a\nline  \n");
  });

  it("maps a permission error to a short message", async () => {
    const path = join(root, "areas/ro.md");
    writeFileSync(path, "x\n");
    chmodSync(path, 0o444);
    if (process.getuid?.() === 0) {
      return;
    }
    await expect(appendNote({ root, path: "areas/ro.md", text: "y" })).rejects.toThrow(
      "no permission",
    );
  });
});

describe("getNotePathsFromPath", () => {
  it("returns the absolute and workspace-relative paths", () => {
    expect(getNotePathsFromPath({ root: "/w", path: "areas/a.md" })).toEqual({
      absolute: "/w/areas/a.md",
      relative: "areas/a.md",
    });
  });
});
