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
