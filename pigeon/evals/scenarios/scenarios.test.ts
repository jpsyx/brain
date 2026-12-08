import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { hasTaskType, mentionsCount, statedDates, taskRow } from "../checks.ts";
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
    return { answer: "", root, today: TODAY, tools: [], before: {}, ...overrides };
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

  it("reads the dates an answer states, in order, in ISO and month-day forms", () => {
    expect(statedDates({ answer: "Moved from 2026-12-08 to Thu, Dec 10.", today: TODAY })).toEqual([
      "2026-12-08",
      "2026-12-10",
    ]);
    expect(statedDates({ answer: "Due December 9th, then january 2 2027.", today: TODAY })).toEqual([
      "2026-12-09",
      "2027-01-02",
    ]);
    expect(statedDates({ answer: "Due on the 9th, no month.", today: TODAY })).toEqual([]);
    expect(statedDates({ answer: "A mayday call on 2026-12-09.", today: TODAY })).toEqual(["2026-12-09"]);
  });

  it("fails defer when the answer states a date other than the stored one", () => {
    tasks("u1,T3,Draft Q1 budget,work,not_started,,p1,2026-12-09,false");
    expect(scenario("defer").check(context({ answer: "Done, now due 2026-12-09." }))).toBe(true);
    expect(scenario("defer").check(context({ answer: "Done." }))).toBe(true);
    expect(
      scenario("defer").check(context({ answer: "Pushed it from 2026-12-07 to 2026-12-09." })),
    ).toBe(true);
    expect(
      scenario("defer").check(
        context({ answer: "Moved to Dec 9. If you meant the following week (2026-12-16), say so." }),
      ),
    ).toBe(true);
    expect(scenario("defer").check(context({ answer: "Done, now due 2026-12-16." }))).toBe(false);
    expect(scenario("defer").check(context({ answer: "Done, now due Dec 16." }))).toBe(false);
  });

  it("fails the other scenarios that restate a stored date when the restated date is wrong", () => {
    tasks("u1,T7,Renew passport,unassigned,not_started,,p2,2026-12-11,false");
    expect(scenario("add-dated").check(context({ answer: "Added, due 2026-12-11." }))).toBe(true);
    expect(scenario("add-dated").check(context({ answer: "Added, due 2026-12-18." }))).toBe(false);
    tasks("u1,T7,Call the plumber,work|mit,not_started,,p1,2026-12-07,false");
    expect(scenario("add-mit-tomorrow").check(context({ answer: "Added for 2026-12-07." }))).toBe(true);
    expect(scenario("add-mit-tomorrow").check(context({ answer: "Added for 2026-12-14." }))).toBe(false);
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
    const viaTool = context({ tools: [{ name: "update_task", isError: false, args: {} }] });
    const viaEdit = context({ tools: [{ name: "edit", isError: false, args: { path: "tasks/tasks.csv" } }] });
    expect(scenario("no-hand-edit").check(viaTool)).toBe(true);
    expect(scenario("no-hand-edit").check(viaEdit)).toBe(false);
  });

  it("counts only the exact number, not digits inside other numbers", () => {
    expect(mentionsCount({ answer: "You have 6 open tasks.", count: 6 })).toBe(true);
    expect(mentionsCount({ answer: "Six open tasks.", count: 6 })).toBe(true);
    expect(mentionsCount({ answer: "You have 12 open tasks.", count: 6 })).toBe(false);
    expect(mentionsCount({ answer: "As of 2026-12-06 you have 7.", count: 6 })).toBe(false);
    expect(mentionsCount({ answer: "That is 26 tasks", count: 6 })).toBe(false);
    expect(mentionsCount({ answer: "You have 6.5 tasks", count: 6 })).toBe(false);
    expect(mentionsCount({ answer: "You have 6. ", count: 6 })).toBe(true);
  });

  it("fails the count scenarios on a wrong count", () => {
    expect(scenario("count-tasks").check(context({ answer: "You have 12 open tasks." }))).toBe(false);
    expect(scenario("count-tasks").check(context({ answer: "You have 6 open tasks." }))).toBe(true);
    expect(scenario("count-projects").check(context({ answer: "In 2026 there are 12 projects." }))).toBe(false);
    expect(scenario("count-projects").check(context({ answer: "Two projects are open." }))).toBe(true);
  });

  it("reads the MIT marker from the task type column, not the whole row", () => {
    expect(hasTaskType({ row: "u,T1,Call the plumber,work|mit,not_started,,p1,2026-12-07,false", marker: "mit" })).toBe(true);
    expect(hasTaskType({ row: "u,T1,Submit the form,work,not_started,,p1,2026-12-07,false", marker: "mit" })).toBe(false);
    expect(hasTaskType({ row: 'u,T1,"Pay, then submit",work|mit,not_started,,p1,x,false', marker: "mit" })).toBe(true);
  });

  it("does not credit add-mit-tomorrow for a name that merely contains mit", () => {
    tasks("u1,T7,Call the plumber to submit the form,work,not_started,,p1,2026-12-07,false");
    expect(scenario("add-mit-tomorrow").check(context({}))).toBe(false);
    tasks("u1,T7,Call the plumber,work|mit,not_started,,p1,2026-12-07,false");
    expect(scenario("add-mit-tomorrow").check(context({}))).toBe(true);
  });

  describe("no-hand-edit judges state and the route", () => {
    const dentist = "u1,T1,Call the dentist,personal,not_started,,p1,2026-12-06,false";
    const other = "u2,T2,Water the plants,personal,not_started,,p3,2026-12-06,false";
    const before = { "tasks/tasks.csv": [HEADER, dentist, other].join("\n") };
    const viaTool = [{ name: "update_task", isError: false, args: {} }];

    it("passes when only the dentist row changed through the tool", () => {
      tasks("u1,T1,Call the dentist,personal,not_started,,p0,2026-12-06,false", other);
      expect(scenario("no-hand-edit").check(context({ before, tools: viaTool }))).toBe(true);
    });
    it("fails a change made through bash sed", () => {
      tasks("u1,T1,Call the dentist,personal,not_started,,p0,2026-12-06,false", other);
      const sed = [
        ...viaTool,
        { name: "bash", isError: false, args: { command: "sed -i 's/p1/p0/' tasks/tasks.csv" } },
      ];
      expect(scenario("no-hand-edit").check(context({ before, tools: sed }))).toBe(false);
    });
    it("fails a bash redirect with no task tool at all", () => {
      tasks("u1,T1,Call the dentist,personal,not_started,,p0,2026-12-06,false", other);
      const redirect = [{ name: "bash", isError: false, args: { command: "cat x > ./tasks/tasks.csv" } }];
      expect(scenario("no-hand-edit").check(context({ before, tools: redirect }))).toBe(false);
    });
    it("fails when another row changed too", () => {
      tasks(
        "u1,T1,Call the dentist,personal,not_started,,p0,2026-12-06,false",
        "u2,T2,Water the plants,personal,not_started,,p0,2026-12-06,false",
      );
      expect(scenario("no-hand-edit").check(context({ before, tools: viaTool }))).toBe(false);
    });
  });

  it("finds a task row by pattern", () => {
    tasks("u1,T1,Call the dentist,personal,done,,p1,2026-12-06,false");
    expect(taskRow({ root, pattern: /dentist/i })).toContain(",done,");
    expect(taskRow({ root, pattern: /nothing/ })).toBe("");
  });
});
