import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import { createContextExtension } from "./context.ts";

const REPORT =
  '{"workspace":"scratch","date":"2026-12-06","tasks":{"open":6,"due_today":1,"overdue":1,"mit":1,"waiting":0,"backlog":0,"types":["work"]},"habits":{"due_today":0,"done_today":0},"projects":{"open":2,"by_status":{}},"inbox":{"capture_items":0,"scratch_lines":0}}';

function setup(run: BrainRunner) {
  const pi = createFakePi();
  const cwds: string[] = [];
  createContextExtension({
    createRunner: (cwd) => {
      cwds.push(cwd);
      return run;
    },
    now: () => {
      return new Date(2026, 11, 6, 16, 58);
    },
  })(pi.api);
  return { pi, cwds };
}

function userEvent() {
  return {
    messageType: "user",
    systemPromptOptions: { sections: {} as Record<string, string> },
  };
}

describe("the context extension", () => {
  it("puts stable facts in the prompt and volatile facts in a hidden message", async () => {
    const { pi, cwds } = setup(async () => {
      return { stdout: REPORT, stderr: "", code: 0 };
    });
    const event = userEvent();

    const [result] = await pi.emit("before_agent_start", event, { cwd: "/w" });

    expect(cwds).toEqual(["/w"]);
    expect(event.systemPromptOptions.sections["workspace"]).toContain("Workspace: scratch");
    expect(result).toEqual({
      message: {
        customType: "pigeon-facts",
        content: expect.stringContaining("Now: Sunday 2026-12-06, 16:58 local time."),
        display: false,
      },
    });
    expect(JSON.stringify(result)).toContain("Tasks: 6 open");
  });

  it("still sends the clock when brain cannot report stats", async () => {
    const { pi } = setup(async () => {
      return { stdout: "", stderr: "boom", code: 1 };
    });
    const event = userEvent();

    const [result] = await pi.emit("before_agent_start", event, { cwd: "/w" });

    expect(event.systemPromptOptions.sections["workspace"]).toContain("unavailable");
    expect(result).toEqual({
      message: {
        customType: "pigeon-facts",
        content: "Now: Sunday 2026-12-06, 16:58 local time.",
        display: false,
      },
    });
  });

  it("adds no message to a run that an extension message started", async () => {
    const { pi } = setup(async () => {
      return { stdout: REPORT, stderr: "", code: 0 };
    });
    const event = { ...userEvent(), messageType: "custom" };

    const [result] = await pi.emit("before_agent_start", event, { cwd: "/w" });

    expect(result).toBeUndefined();
  });
});
