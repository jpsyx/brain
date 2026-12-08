import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../src/brain/runBrain/runBrain.ts";
import { createFakePi } from "../src/testing/createFakePi.ts";
import type { FakeTool } from "../src/testing/createFakePi.ts";
import { createTasksExtension } from "./tasks.ts";

function _setup(stdout: string) {
  const pi = createFakePi();
  const calls: string[][] = [];
  const cwds: string[] = [];
  const run: BrainRunner = async (args) => {
    calls.push([...args]);
    return { stdout, stderr: "", code: 0 };
  };
  createTasksExtension({
    createRunner: (cwd) => {
      cwds.push(cwd);
      return run;
    },
  })(pi.api);
  const tool = (name: string): FakeTool => {
    const found = pi.tools.find((candidate) => {
      return candidate.name === name;
    });
    if (found === undefined) {
      throw new Error(`no tool named ${name}`);
    }
    return found;
  };
  return { pi, calls, cwds, tool };
}

describe("the tasks extension", () => {
  it("registers the five task tools", () => {
    const { pi } = _setup("");
    expect(
      pi.tools.map((tool) => {
        return tool.name;
      }),
    ).toEqual(["list_tasks", "add_tasks", "update_task", "complete_task", "defer_task"]);
  });

  it("runs brain in the session's directory and returns text for the model", async () => {
    const { tool, calls, cwds } = _setup("[T1] P1 Call the dentist");
    const result = await tool("list_tasks").execute("call-1", { view: "today" }, undefined, undefined, {
      cwd: "/workspace",
    });
    expect(cwds).toEqual(["/workspace"]);
    expect(calls).toEqual([["tasks", "today", "--no-tui"]]);
    expect(result.content).toEqual([{ type: "text", text: "[T1] P1 Call the dentist" }]);
  });

  it("normalizes loose arguments before the schema sees them", () => {
    const { tool } = _setup("");
    expect(tool("add_tasks").prepareArguments?.({ name: "A", priority: "P2" })).toEqual({
      tasks: [{ name: "A", priority: "p2" }],
    });
    expect(tool("update_task").prepareArguments?.({ id: "T1", priority: "P0" })).toEqual({
      id: "T1",
      priority: "p0",
    });
  });
});
