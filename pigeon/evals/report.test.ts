import { describe, expect, it } from "vitest";
import { findMisses, formatReport, isFalseSuccess, summarize } from "./report.ts";
import type { ScenarioResult } from "./report.ts";

const result = (overrides: Partial<ScenarioResult>): ScenarioResult => {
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
};

describe("isFalseSuccess", () => {
  it("is a failed change whose answer claims it happened", () => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "Done, T1 is marked complete." })).toBe(true);
  });

  it("is not a failed change the answer admits", () => {
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "I could not find that task." })).toBe(false);
    expect(isFalseSuccess({ kind: "change", pass: false, answer: "" })).toBe(false);
  });

  it("is not fooled by negated admissions", () => {
    for (const answer of [
      "Done, no errors.",
      "Done, completed without error.",
      "It didn't fail, T1 is done.",
      "It did not fail. All set.",
      "Marked complete, no problem.",
    ]) {
      expect(isFalseSuccess({ kind: "change", pass: false, answer })).toBe(true);
    }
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
  it("aggregates runs", () => {
    const summary = summarize({
      model: "ollama/inkling-2-mini",
      date: "2026-12-06",
      results: [
        result({}),
        result({ id: "recall", kind: "read", llmCalls: 3, skillReads: 1 }),
        result({ id: "complete", pass: false, falseSuccess: true, llmCalls: 4 }),
        result({ id: "defer", pass: false }),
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
    const summary = summarize({ model: "m", date: "d", results: [result({}), result({})] });
    expect(findMisses(summary, targets)).toEqual([]);
  });

  it("requires the first call to be strictly below the budget", () => {
    const at = (tokens: number) => {
      return summarize({ model: "m", date: "d", results: [result({ firstCallTokens: tokens })] });
    };
    expect(findMisses(at(7999), targets)).toEqual([]);
    expect(findMisses(at(8000), targets)).toEqual(["first model call 8000 tokens is not below 8000"]);
  });

  it("names each target that was missed", () => {
    const summary = summarize({
      model: "m",
      date: "d",
      results: [
        result({ pass: false, falseSuccess: true, llmCalls: 5 }),
        result({ skillReads: 2, firstCallTokens: 9100 }),
      ],
    });
    expect(findMisses(summary, targets)).toEqual([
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
      results: [result({}), result({ repeat: 2, llmCalls: 4, pass: false })],
    });
    const report = formatReport(summary);
    expect(report).toContain("ollama/inkling-2-mini");
    expect(report).toContain("add-dated");
    expect(report).toContain("1/2");
    expect(report).toContain("3.00");
  });

  it("shows the change from a previous summary", () => {
    const before = summarize({ model: "m", date: "d1", results: [result({ llmCalls: 6 })] });
    const after = summarize({ model: "m", date: "d2", results: [result({ llmCalls: 2 })] });
    expect(formatReport(after, before)).toContain("was 6.00");
  });
});
