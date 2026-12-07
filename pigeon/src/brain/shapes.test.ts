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
