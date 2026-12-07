import { describe, expect, it } from "vitest";
import { capLines, compactListing, formatDue } from "./format.ts";

describe("compactListing", () => {
  it("drops blank lines and trailing spaces", () => {
    expect(compactListing("== Today ==  \n\n[T1] P1 Call  \n        not started\n")).toEqual([
      "== Today ==",
      "[T1] P1 Call",
      "        not started",
    ]);
  });
});

describe("capLines", () => {
  it("returns everything when it fits", () => {
    expect(capLines({ lines: ["a", "b"], max: 2, hint: "Narrow it." })).toBe("a\nb");
  });

  it("cuts and says how much was cut and what to do", () => {
    expect(capLines({ lines: ["a", "b", "c", "d"], max: 2, hint: "Narrow it." })).toBe(
      "a\nb\n(2 more lines not shown. Narrow it.)",
    );
  });
});

describe("formatDue", () => {
  it("adds the weekday so a wrong date is visible", () => {
    expect(formatDue("2026-12-11")).toBe("due Fri 2026-12-11");
  });

  it("says when there is no due date", () => {
    expect(formatDue(null)).toBe("no due date");
  });

  it("echoes anything that is not a date as it is", () => {
    expect(formatDue("someday")).toBe("due someday");
  });
});
