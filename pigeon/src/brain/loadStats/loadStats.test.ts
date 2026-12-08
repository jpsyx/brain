import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../runBrain/runBrain.ts";
import { loadStats } from "./loadStats.ts";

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
