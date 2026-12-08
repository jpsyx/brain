import { Value } from "typebox/value";
import { describe, expect, it } from "vitest";
import type { BrainResult, BrainRunner } from "../../brain/runBrain/runBrain.ts";
import {
  addTasks,
  addTasksSchema,
  completeTasks,
  deferTask,
  listTasks,
  prepareAddArguments,
  prepareUpdateArguments,
  updateTask,
} from "./tasks.ts";

/** A runner that records its calls and answers from a queue. */
function _fakeRunner(replies: Partial<BrainResult>[]) {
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
    const { run, calls } = _fakeRunner([
      { stdout: "== Today ==\n   1 shown / 6 total\n\n[T1] P1 Call the dentist  -- TODAY\n        not started\n" },
    ]);
    const text = await listTasks({ run, params: { view: "today" } });
    expect(calls).toEqual([["tasks", "today", "--no-tui"]]);
    expect(text).toBe(
      "== Today ==\n   1 shown / 6 total\n[T1] P1 Call the dentist  -- TODAY\n        not started",
    );
  });

  it("defaults to every open task and passes a search through", async () => {
    const { run, calls } = _fakeRunner([{ stdout: "(no tasks match)" }]);
    await listTasks({ run, params: { search: " dentist " } });
    expect(calls).toEqual([["tasks", "all", "--no-tui", "--search=dentist"]]);
  });

  it("throws brain's own message when the listing fails", async () => {
    const { run } = _fakeRunner([{ code: 2, stderr: "unknown view" }]);
    await expect(listTasks({ run, params: {} })).rejects.toThrow("unknown view");
  });
});

describe("addTasks", () => {
  it("adds each task with the date phrase passed through, and echoes the resolved weekday", async () => {
    const { run, calls } = _fakeRunner([
      { stdout: '{"created":[{"id":"T7","name":"Renew passport","kind":"task","due":"2026-12-11"}]}' },
    ]);
    const text = await addTasks({ run, params: {
      tasks: [{ name: "Renew passport", priority: "p2", due: "next friday" }],
    } });
    expect(calls).toEqual([
      ["tasks", "add", "--name=Renew passport", "--priority=p2", "--type=unassigned", "--json", "--due=next friday"],
    ]);
    expect(text).toBe("Added T7 Renew passport · p2 · due Fri 2026-12-11");
  });

  it("carries every optional field", async () => {
    const { run, calls } = _fakeRunner([
      { stdout: '{"created":[{"id":"T8","name":"Send invoice","kind":"task","due":null}]}' },
    ]);
    await addTasks({ run, params: {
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
    } });
    expect(calls[0]).toEqual([
      "tasks", "add", "--name=Send invoice", "--priority=p1", "--type=work|mit", "--json",
      "--hard-deadline", "--duration=30", "--notes=-- attach the PDF", "--project=work__launch-newsletter",
    ]);
  });

  it("says which tasks were already added when a later one fails, so a retry does not duplicate them", async () => {
    const { run } = _fakeRunner([
      { stdout: '{"created":[{"id":"T7","name":"Buy Dune","kind":"task","due":null}]}' },
      { code: 1, stderr: "invalid --due 'smarch 3'" },
    ]);
    await expect(
      addTasks({ run, params: {
        tasks: [
          { name: "Buy Dune", priority: "p3" },
          { name: "Buy Neuromancer", priority: "p3", due: "smarch 3" },
        ],
      } }),
    ).rejects.toThrow(
      'Could not add "Buy Neuromancer": invalid --due \'smarch 3\'. Already added, do not add again: T7 Buy Dune.',
    );
  });
});

describe("addTasks safety", () => {
  it("does not report failure, or invite a duplicate, when brain added the task but its reply is unreadable", async () => {
    const { run } = _fakeRunner([{ stdout: "not json at all" }]);
    const text = await addTasks({ run, params: { tasks: [{ name: "Renew passport", priority: "p2" }] } });
    expect(text).toContain("brain added");
    expect(text).toContain("list_tasks");
    expect(text).toContain("Renew passport");
    expect(text).not.toContain("not json");
  });

  it("rejects a type containing | before running brain, so categories cannot be smuggled", async () => {
    const { run, calls } = _fakeRunner([]);
    await expect(
      addTasks({ run, params: {
        tasks: [
          { name: "A", priority: "p2" },
          { name: "B", priority: "p2", type: "work|mit" },
        ],
      } }),
    ).rejects.toThrow('type must be one category without "|"');
    expect(calls).toEqual([]);
  });

  it("requires a whole, positive duration", () => {
    const task = { name: "A", priority: "p2" };
    expect(Value.Check(addTasksSchema, { tasks: [{ ...task, duration_minutes: 30 }] })).toBe(true);
    expect(Value.Check(addTasksSchema, { tasks: [{ ...task, duration_minutes: 0 }] })).toBe(false);
    expect(Value.Check(addTasksSchema, { tasks: [{ ...task, duration_minutes: 1.5 }] })).toBe(false);
  });
});

describe("updateTask", () => {
  it("sends only the fields given and reports what changed", async () => {
    const { run, calls } = _fakeRunner([
      {
        stdout:
          '{"task_id":"T3","task_name":"Draft Q1 budget","kind":"task","changed":[{"field":"due_date","from":"2026-12-07","to":"2026-12-09"}],"due":"2026-12-09"}',
      },
    ]);
    const text = await updateTask({ run, params: { id: "t3", due: "wednesday" } });
    expect(calls).toEqual([["tasks", "set", "--json", "--due=wednesday", "--", "t3"]]);
    expect(text).toBe(
      "Updated T3 Draft Q1 budget: due_date 2026-12-07 -> 2026-12-09. Now due Wed 2026-12-09.",
    );
  });

  it("clears the due date with an empty string", async () => {
    const { run, calls } = _fakeRunner([
      { stdout: '{"task_id":"T3","task_name":"X","kind":"task","changed":[{"field":"due_date","from":"2026-12-07","to":""}],"due":null}' },
    ]);
    const text = await updateTask({ run, params: { id: "T3", due: "" } });
    expect(calls[0]).toEqual(["tasks", "set", "--json", "--due=", "--", "T3"]);
    expect(text).toBe("Updated T3 X: due_date 2026-12-07 -> (empty). Now no due date.");
  });

  it("puts a flag-like id after -- so it cannot be read as a flag", async () => {
    const { run, calls } = _fakeRunner([{ code: 1, stderr: "no task matched '--no-count'" }]);
    await expect(updateTask({ run, params: { id: "--no-count", name: "X" } })).rejects.toThrow(
      "no task matched '--no-count'",
    );
    expect(calls).toEqual([["tasks", "set", "--json", "--name=X", "--", "--no-count"]]);
  });

  it("throws brain's own message when the update fails", async () => {
    const { run } = _fakeRunner([{ code: 1, stderr: "no task matched 'T99'" }]);
    await expect(updateTask({ run, params: { id: "T99", name: "X" } })).rejects.toThrow("no task matched 'T99'");
  });

  it("does not surface raw JSON or fail when brain applied the change but its reply is unreadable", async () => {
    const { run } = _fakeRunner([{ stdout: '{"surprise":true}' }]);
    const text = await updateTask({ run, params: { id: "T3", name: "X" } });
    expect(text).toContain("brain applied the update");
    expect(text).toContain("list_tasks");
    expect(text).not.toContain("surprise");
  });

  it("refuses a call that changes nothing, before running brain", async () => {
    const { run, calls } = _fakeRunner([]);
    await expect(updateTask({ run, params: { id: "T3" } })).rejects.toThrow(
      "Give at least one field to change",
    );
    expect(calls).toEqual([]);
  });
});

describe("completeTasks", () => {
  it("completes each id and reports brain's confirmation, which brain writes to stderr", async () => {
    const { run, calls } = _fakeRunner([
      { stderr: "done: T1  Renew passport" },
      { stderr: "done: h3  Water plants\n  next due: 2026-12-08" },
    ]);
    const text = await completeTasks({ run, params: { ids: ["T1", " h3 "] } });
    expect(calls).toEqual([
      ["tasks", "complete", "--", "T1"],
      ["tasks", "complete", "--", "h3"],
    ]);
    expect(text).toBe("done: T1  Renew passport\ndone: h3  Water plants\n  next due: 2026-12-08");
  });

  it("drops brain's persona reminder and falls back when brain says nothing", async () => {
    const { run } = _fakeRunner([
      { stderr: "test-user has no persona yet. run `brain persona set role=<ROLE>`\ndone: T1  Renew passport" },
      {},
    ]);
    expect(await completeTasks({ run, params: { ids: ["T1", "T2"] } })).toBe(
      "done: T1  Renew passport\nCompleted T2",
    );
  });

  it("says what was already completed when one fails", async () => {
    const { run } = _fakeRunner([
      { stderr: "done: T1  Renew passport" },
      { code: 1, stderr: "no task matched 'T99'" },
    ]);
    await expect(completeTasks({ run, params: { ids: ["T1", "T99"] } })).rejects.toThrow(
      "Could not complete T99: no task matched 'T99'. Already completed: T1.",
    );
  });
});

describe("deferTask", () => {
  it("puts a flag-like id or target after -- so neither can be read as a flag", async () => {
    const { run, calls } = _fakeRunner([{ code: 1, stderr: "unknown defer target '--no-count'" }]);
    await expect(deferTask({ run, params: { id: "-x", to: "--no-count" } })).rejects.toThrow(
      "unknown defer target",
    );
    expect(calls).toEqual([["tasks", "defer", "--", "-x", "--no-count"]]);
  });

  it("throws brain's own message when the defer fails", async () => {
    const { run } = _fakeRunner([{ code: 1, stderr: "no task matched 'T99'" }]);
    await expect(deferTask({ run, params: { id: "T99", to: "friday" } })).rejects.toThrow(
      "no task matched 'T99'",
    );
  });

  const REPORT =
    "deferred: T3  Draft Q1 budget\n  due_date: 2026-12-08 \u2192 2026-12-10\n  defer_count: 0 \u2192 1\n  priority: p0 \u2192 p1  (defer-demote)";

  it("hands the model brain's report from stderr, with the date it resolved", async () => {
    const { run, calls } = _fakeRunner([{ stderr: REPORT }]);
    const text = await deferTask({ run, params: { id: "T3", to: "next thursday" } });
    expect(calls).toEqual([["tasks", "defer", "--", "T3", "next thursday"]]);
    expect(text).toContain("due_date: 2026-12-08 \u2192 2026-12-10");
    expect(text).toContain("priority: p0 \u2192 p1");
    expect(text).toContain("Now due Thu 2026-12-10.");
  });

  it("prefers stdout when brain ever writes its report there", async () => {
    const { run } = _fakeRunner([{ stdout: REPORT, stderr: "noise" }]);
    expect(await deferTask({ run, params: { id: "T3", to: "next thursday" } })).toContain("2026-12-10");
  });

  it("does not invent a date when brain's report has none", async () => {
    const { run } = _fakeRunner([{ stderr: "deferred: T3  Draft Q1 budget" }]);
    const text = await deferTask({ run, params: { id: "T3", to: "friday" } });
    expect(text).toBe("deferred: T3  Draft Q1 budget");
  });

  it("says so, without a date, when brain printed nothing", async () => {
    const { run } = _fakeRunner([{}]);
    expect(await deferTask({ run, params: { id: "T3", to: "friday" } })).toBe(
      "Deferred T3. brain printed no report, so check the new date with list_tasks.",
    );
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
