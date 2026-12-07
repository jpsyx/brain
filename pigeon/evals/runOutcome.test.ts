import { describe, expect, it } from "vitest";
import { classifyProcess, stderrTail } from "./runOutcome.ts";

describe("stderrTail", () => {
  it("keeps only the end of long output", () => {
    const tail = stderrTail(`${"a".repeat(5000)}END`, 100);
    expect(tail.length).toBeLessThanOrEqual(100);
    expect(tail.endsWith("END")).toBe(true);
  });
  it("trims whitespace and handles empty output", () => {
    expect(stderrTail("  boom \n", 100)).toBe("boom");
    expect(stderrTail("", 100)).toBe("");
  });
});

describe("classifyProcess", () => {
  it("treats a clean exit as not crashed", () => {
    expect(classifyProcess({ status: 0, signal: null, stderr: "" }).crashed).toBe(false);
  });
  it("treats a nonzero exit as crashed and keeps the evidence", () => {
    const outcome = classifyProcess({ status: 3, signal: null, stderr: "no model\n" });
    expect(outcome).toMatchObject({ crashed: true, exitStatus: 3, signal: null, stderrTail: "no model" });
    expect(outcome.description).toContain("exit 3");
  });
  it("treats a signal as crashed", () => {
    const outcome = classifyProcess({ status: null, signal: "SIGKILL", stderr: "" });
    expect(outcome.crashed).toBe(true);
    expect(outcome.description).toContain("SIGKILL");
  });
  it("treats a timeout or spawn error as crashed", () => {
    const outcome = classifyProcess({ status: null, signal: null, stderr: "", error: "timed out after 600s" });
    expect(outcome.crashed).toBe(true);
    expect(outcome.description).toContain("timed out");
  });
});
