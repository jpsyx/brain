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
