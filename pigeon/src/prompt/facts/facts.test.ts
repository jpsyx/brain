import { describe, expect, it } from "vitest";
import type { StatsReport } from "../../brain/shapes/shapes.ts";
import { formatClock, makeFactsMessageFromStats, makeWorkspaceSectionFromStats } from "./facts.ts";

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

describe("makeWorkspaceSectionFromStats", () => {
  it("holds only facts that rarely change", () => {
    const section = makeWorkspaceSectionFromStats(STATS);
    expect(section).toContain("Workspace: scratch");
    expect(section).toContain("finance, work");
    expect(section).not.toMatch(/\d{4}-\d{2}-\d{2}/);
    expect(section).not.toContain("open");
  });

  it("says so when no category is in use yet", () => {
    const section = makeWorkspaceSectionFromStats({
      ...STATS,
      tasks: { ...STATS.tasks, types: [] },
    });
    expect(section).toContain("none yet");
  });

  it("degrades to one line when stats are unavailable", () => {
    expect(makeWorkspaceSectionFromStats(undefined)).toBe(
      "Workspace facts are unavailable right now. The tools still work.",
    );
  });
});

describe("makeFactsMessageFromStats", () => {
  it("carries the clock and the counts", () => {
    const message = makeFactsMessageFromStats({ now: SUNDAY_AFTERNOON, stats: STATS });
    expect(message).toContain("Now: Sunday 2026-12-06, 16:58 local time.");
    expect(message).toContain("Tasks: 6 open, 1 due today, 1 overdue, 1 MIT, 0 waiting, 2 in backlog.");
    expect(message).toContain("Habits: 1 due today, 0 done.");
    expect(message).toContain("Projects: 2 open.");
    expect(message).toContain("In-basket: 0 capture items, 2 scratch lines.");
  });

  it("carries only the clock when stats are unavailable", () => {
    expect(makeFactsMessageFromStats({ now: SUNDAY_AFTERNOON, stats: undefined })).toBe(
      "Now: Sunday 2026-12-06, 16:58 local time.",
    );
  });
});
