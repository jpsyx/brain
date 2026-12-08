import { describe, expect, it } from "vitest";
import { classifyProcess, stderrTail } from "./runOutcome.ts";

describe("stderrTail", () => {
  it("keeps only the end of long output", () => {
    const tail = stderrTail({ text: `${"a".repeat(5000)}END`, limit: 100 });
    expect(tail.length).toBeLessThanOrEqual(100);
    expect(tail.endsWith("END")).toBe(true);
  });
  it("trims surrounding whitespace and returns empty for empty output", () => {
    expect(stderrTail({ text: "  boom \n", limit: 100 })).toBe("boom");
    expect(stderrTail({ text: "", limit: 100 })).toBe("");
  });
});

describe("classifyProcess", () => {
  it("treats a clean exit as not crashed", () => {
    expect(classifyProcess({ status: 0, stderr: "" }).crashed).toBe(false);
  });
  it("treats a nonzero exit as crashed and keeps the evidence", () => {
    const outcome = classifyProcess({ status: 3, stderr: "no model\n" });
    expect(outcome).toMatchObject({ crashed: true, exitStatus: 3, stderrTail: "no model" });
    expect(outcome.description).toContain("exit 3");
  });
  it("treats a signal as crashed", () => {
    const outcome = classifyProcess({ signal: "SIGKILL", stderr: "" });
    expect(outcome.crashed).toBe(true);
    expect(outcome.description).toContain("SIGKILL");
  });
  it("treats a timeout or spawn error as crashed", () => {
    const outcome = classifyProcess({ stderr: "", error: "timed out after 600s" });
    expect(outcome.crashed).toBe(true);
    expect(outcome.description).toContain("timed out");
  });
});
