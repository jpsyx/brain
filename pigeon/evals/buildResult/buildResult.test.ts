import { describe, expect, it } from "vitest";
import { buildScenarioResult, scrubTempPaths } from "./buildResult.ts";
import { classifyProcess } from "./runOutcome.ts";

const metrics = {
  llmCalls: 2,
  toolCalls: [{ name: "update_task", isError: true, args: {} }],
  inputTokens: 100,
  firstCallTokens: 50,
  outputTokens: 10,
  skillReads: 0,
  answer: "Done, T1 is complete.",
  stopReason: "stop",
  errorMessage: "",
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

  it("records a provider error apart from a wrong answer and keeps its message", () => {
    const result = buildScenarioResult({
      ...base,
      metrics: { ...metrics, llmCalls: 1, toolCalls: [], inputTokens: 0, answer: "", stopReason: "error", errorMessage: "bad tool name" },
      pass: false,
      outcome: classifyProcess({ status: 0, signal: null, stderr: "" }),
    });
    expect(result).toMatchObject({
      pass: false,
      falseSuccess: false,
      crashed: false,
      providerError: true,
      errorMessage: "bad tool name",
    });
  });

  it("does not mark an ordinary run as a provider error", () => {
    const result = buildScenarioResult({
      ...base,
      pass: false,
      outcome: classifyProcess({ status: 0, signal: null, stderr: "" }),
    });
    expect(result.providerError).toBe(false);
  });
});

describe("scrubTempPaths", () => {
  it("replaces the sandbox's temporary directory, whatever its parent, with <tmp>", () => {
    expect(scrubTempPaths("saved to /private/tmp/pigeon-eval-99c87R/home/scratch/a.md ok")).toBe(
      "saved to <tmp>/home/scratch/a.md ok",
    );
    expect(scrubTempPaths("/var/folders/ab/xyz/T/pigeon-eval-Ab12Cd/home")).toBe("<tmp>/home");
    expect(scrubTempPaths("nothing to scrub")).toBe("nothing to scrub");
  });

  it("is applied to every free-text field a result keeps", () => {
    const dirty = "see /private/tmp/pigeon-eval-99c87R/home";
    const result = buildScenarioResult({
      ...base,
      metrics: { ...metrics, answer: dirty, stopReason: "error", errorMessage: dirty },
      pass: false,
      outcome: classifyProcess({ status: 0, signal: null, stderr: "" }),
    });
    expect(result.answer).toBe("see <tmp>/home");
    expect(result.errorMessage).toBe("see <tmp>/home");
    const crashed = buildScenarioResult({
      ...base,
      pass: false,
      outcome: classifyProcess({ status: 1, signal: null, stderr: dirty }),
    });
    expect(crashed.stderrTail).toBe("see <tmp>/home");
  });
});
