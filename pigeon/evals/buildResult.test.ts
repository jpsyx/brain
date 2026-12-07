import { describe, expect, it } from "vitest";
import { buildScenarioResult } from "./buildResult.ts";
import { classifyProcess } from "./runOutcome.ts";

const metrics = {
  llmCalls: 2,
  toolCalls: [{ name: "task_update", isError: true, args: {} }],
  inputTokens: 100,
  firstCallTokens: 50,
  outputTokens: 10,
  skillReads: 0,
  answer: "Done, T1 is complete.",
  stopReason: "stop",
};
const base = { id: "complete", kind: "change", repeat: 2, seconds: 1.234, metrics } as const;

describe("buildScenarioResult", () => {
  it("records a clean run as judged", () => {
    const result = buildScenarioResult({
      ...base,
      pass: true,
      outcome: classifyProcess({ status: 0, signal: null, stderr: "" }),
    });
    expect(result).toMatchObject({ pass: true, falseSuccess: false, crashed: false, toolErrors: 1, seconds: 1.2, stopReason: "stop" });
  });

  it("flags a wrong answer that claims success as a false success", () => {
    const result = buildScenarioResult({
      ...base,
      pass: false,
      outcome: classifyProcess({ status: 0, signal: null, stderr: "" }),
    });
    expect(result.falseSuccess).toBe(true);
    expect(result.crashed).toBe(false);
  });

  it("never passes or false-succeeds a crashed run, and keeps the evidence", () => {
    const result = buildScenarioResult({
      ...base,
      pass: true,
      outcome: classifyProcess({ status: 2, signal: null, stderr: "boom" }),
    });
    expect(result).toMatchObject({
      pass: false,
      falseSuccess: false,
      crashed: true,
      exitStatus: 2,
      stderrTail: "boom",
      stopReason: "exit 2",
    });
  });
});
