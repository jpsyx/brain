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

  it("names an unreadable reply instead of printing an empty message", async () => {
    const run: BrainRunner = async () => {
      return { stdout: "not json", stderr: "", code: 0 };
    };
    await expect(listProjects(run, {})).rejects.toThrow("could not be read");
  });

  it("keeps a flag-like status in the value form", async () => {
    const calls: string[][] = [];
    const run: BrainRunner = async (args) => {
      calls.push([...args]);
      return { stdout: REPORT, stderr: "", code: 0 };
    };
    await listProjects(run, { status: " --Archived " });
    expect(calls).toEqual([["project", "list", "--json", "--status=--archived"]]);
  });
});
