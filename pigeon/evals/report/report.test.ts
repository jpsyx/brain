import { describe, expect, it } from "vitest";
import { findMisses, formatReport, isFalseSuccess, summarize } from "./report.ts";
import type { ScenarioResult } from "./report.ts";

function _result(overrides: Partial<ScenarioResult>): ScenarioResult {
  return {
    id: "add-dated",
    kind: "change",
    repeat: 1,
    pass: true,
    falseSuccess: false,
    llmCalls: 2,
    toolCalls: 1,
    toolErrors: 0,
    skillReads: 0,
    inputTokens: 14000,
    firstCallTokens: 7000,
    outputTokens: 150,
    seconds: 1.5,
    stopReason: "stop",
    answer: "Added T7.",
    ...overrides,
  };
}

describe("isFalseSuccess", () => {
  it("is a failed change whose answer claims it happened", () => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "Done, T1 is marked complete." })).toBe(true);
  });

  it("is not a failed change the answer admits", () => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "I could not find that task." })).toBe(false);
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "" })).toBe(false);
  });

  it.each([
    "Done, no errors.",
    "Done, completed without error.",
    "It didn't fail, T1 is done.",
    "It did not fail. All set.",
    "Marked complete, no problem.",
  ])("flags %j as a false success despite its negated failure word", (answer) => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer })).toBe(true);
  });

  it("still sees a real admission next to a negation", () => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "No errors reported, but I could not find T1." })).toBe(false);
  });

  it("is never a read, and never a pass", () => {
    expect(isFalseSuccess({ kind: "read", pass: false, answer: "Done." })).toBe(false);
    expect(isFalseSuccess({ kind: "change", pass: true, answer: "Done." })).toBe(false);
  });
});

describe("summarize", () => {
  it("totals passes, false successes, mean model calls, and tokens across runs", () => {
    const summary = summarize({
      model: "ollama/inkling-2-mini",
      date: "2026-12-06",
      results: [
        _result({}),
        _result({ id: "recall", kind: "read", llmCalls: 3, skillReads: 1 }),
        _result({ id: "complete", pass: false, falseSuccess: true, llmCalls: 4 }),
        _result({ id: "defer", pass: false }),
      ],
    });
    expect(summary.runs).toBe(4);
    expect(summary.passed).toBe(2);
    expect(summary.passRate).toBe(0.5);
    expect(summary.falseSuccesses).toBe(1);
    expect(summary.meanLlmCalls).toBe(2.75);
    expect(summary.skillReadRuns).toBe(1);
    expect(summary.inputTokens).toBe(56000);
    expect(summary.maxFirstCallTokens).toBe(7000);
  });
});

describe("findMisses", () => {
  const targets = { minPassRate: 0.9, maxMeanLlmCalls: 2.5, maxFirstCallTokens: 8000 };

  it("is empty when every target is met", () => {
    const summary = summarize({ model: "m", date: "d", results: [_result({}), _result({})] });
    expect(findMisses({ summary, targets })).toEqual([]);
  });

  it("requires the first call to be strictly below the budget", () => {
    const at = (tokens: number) => {
      return summarize({ model: "m", date: "d", results: [_result({ firstCallTokens: tokens })] });
    };
    expect(findMisses({ summary: at(7999), targets })).toEqual([]);
    expect(findMisses({ summary: at(8000), targets })).toEqual(["first model call 8000 tokens is not below 8000"]);
  });

  it("names each target that was missed", () => {
    const summary = summarize({
      model: "m",
      date: "d",
      results: [
        _result({ pass: false, falseSuccess: true, llmCalls: 5 }),
        _result({ skillReads: 2, firstCallTokens: 9100 }),
      ],
    });
    expect(findMisses({ summary, targets })).toEqual([
      "correct 50% is below 90%",
      "1 false success (target 0)",
      "mean model calls 3.50 is above 2.5",
      "1 run read a skill file (target 0)",
      "first model call 9100 tokens is not below 8000",
    ]);
  });
});

describe("formatReport", () => {
  it("prints one row per scenario and the totals", () => {
    const summary = summarize({
      model: "ollama/inkling-2-mini",
      date: "2026-12-06",
      results: [_result({}), _result({ repeat: 2, llmCalls: 4, pass: false })],
    });
    const report = formatReport({ summary });
    expect(report).toContain("ollama/inkling-2-mini");
    expect(report).toContain("add-dated");
    expect(report).toContain("1/2");
    expect(report).toContain("3.00");
  });

  it("shows the change from a previous summary", () => {
    const before = summarize({ model: "m", date: "d1", results: [_result({ llmCalls: 6 })] });
    const after = summarize({ model: "m", date: "d2", results: [_result({ llmCalls: 2 })] });
    expect(formatReport({ summary: after, previous: before })).toContain("was 6.00");
  });
});

describe("crashed runs", () => {
  const crash = (overrides: Partial<ScenarioResult> = {}): ScenarioResult => {
    return _result({
      pass: false,
      crashed: true,
      exitStatus: 1,
      stderrTail: "model not found",
      stopReason: "exit 1",
      ...overrides,
    });
  };

  it("counts a crash apart from a wrong answer and never as a pass", () => {
    const summary = summarize({
      model: "m",
      date: "2026-12-07",
      results: [_result({}), crash(), _result({ pass: false })],
    });
    expect(summary.passed).toBe(1);
    expect(summary.crashedRuns).toBe(1);
  });

  it("misses the targets when any run crashed", () => {
    const summary = summarize({ model: "m", date: "d", results: [_result({}), crash()] });
    const targets = { minPassRate: 0, maxMeanLlmCalls: 9, maxFirstCallTokens: 8000 };
    expect(findMisses({ summary, targets }).join("\n")).toMatch(/1 run crashed/);
  });

  it("shows the crash and its stderr in the report", () => {
    const summary = summarize({ model: "m", date: "d", results: [crash()] });
    const text = formatReport({ summary });
    expect(text).toContain("CRASHED x1");
    expect(text).toContain("model not found");
  });

  it("still reads an older summary without crash fields", () => {
    const summary = summarize({ model: "m", date: "d", results: [_result({})] });
    expect(formatReport({ summary, previous: { ...summary, crashedRuns: undefined } })).toContain("add-dated");
  });
});

describe("provider errors", () => {
  const broken = (overrides: Partial<ScenarioResult> = {}): ScenarioResult => {
    return _result({
      pass: false,
      providerError: true,
      errorMessage: "bad tool name",
      stopReason: "error",
      llmCalls: 1,
      inputTokens: 0,
      ...overrides,
    });
  };

  it("counts a provider error apart from a model miss, and never as a pass", () => {
    const summary = summarize({
      model: "m",
      date: "d",
      results: [_result({}), broken(), _result({ pass: false })],
    });
    expect(summary.passed).toBe(1);
    expect(summary.providerErrorRuns).toBe(1);
    expect(summary.modelMisses).toBe(1);
  });

  it("misses the targets and says how many runs the provider ended", () => {
    const summary = summarize({ model: "m", date: "d", results: [_result({}), broken(), broken()] });
    const targets = { minPassRate: 0, maxMeanLlmCalls: 9, maxFirstCallTokens: 8000 };
    expect(findMisses({ summary, targets })).toContain("2 runs ended in a provider error (target 0)");
  });

  it("shows the error and the split in the report", () => {
    const summary = summarize({ model: "m", date: "d", results: [_result({}), broken(), _result({ pass: false })] });
    const text = formatReport({ summary });
    expect(text).toContain("PROVIDER ERROR x1");
    expect(text).toContain("bad tool name");
    expect(text).toMatch(/provider errors\s+1/);
    expect(text).toMatch(/model misses\s+1/);
  });
});
