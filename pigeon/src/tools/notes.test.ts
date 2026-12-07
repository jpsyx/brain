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

describe("searchNotes hardening", () => {
  const empty = '{"query":"a","total":0,"truncated":false,"hits":[]}';

  it("keeps flag-like words after the separator", async () => {
    const { run, calls } = runnerReturning(empty);
    await searchNotes(run, { query: "--json -x" });
    expect(calls).toEqual([["search", "--json", "--limit=20", "--", "--json", "-x"]]);
  });

  it("clamps the limit to a whole number between 1 and 50", async () => {
    const seen: string[] = [];
    const { run, calls } = runnerReturning(empty);
    for (const limit of [2.9, 0, -3, 500, Number.NaN, Number.POSITIVE_INFINITY]) {
      await searchNotes(run, { query: "a", limit });
      seen.push(calls[calls.length - 1]![2]!);
    }
    expect(seen).toEqual(["--limit=2", "--limit=1", "--limit=1", "--limit=50", "--limit=20", "--limit=50"]);
  });

  it("names an unreadable reply instead of printing an empty message", async () => {
    const { run } = runnerReturning("not json");
    await expect(searchNotes(run, { query: "a" })).rejects.toThrow("could not be read");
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
