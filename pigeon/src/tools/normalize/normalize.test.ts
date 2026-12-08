import { describe, expect, it } from "vitest";
import { normalizeFields, normalizePriority, normalizeStatus } from "./normalize.ts";

describe("normalizePriority", () => {
  it("accepts the spellings a small model produces", () => {
    expect(normalizePriority("P2")).toBe("p2");
    expect(normalizePriority(" p 1 ")).toBe("p1");
    expect(normalizePriority("3")).toBe("p3");
  });

  it("leaves anything else for the schema to reject", () => {
    expect(normalizePriority("urgent")).toBe("urgent");
    expect(normalizePriority(2)).toBe(2);
    expect(normalizePriority(undefined)).toBeUndefined();
  });
});

describe("normalizeStatus", () => {
  it("lower-cases and joins words with underscores", () => {
    expect(normalizeStatus("In Progress")).toBe("in_progress");
    expect(normalizeStatus("not-started")).toBe("not_started");
    expect(normalizeStatus(7)).toBe(7);
  });
});

describe("normalizeFields", () => {
  it("applies each normalizer to its field and keeps the rest", () => {
    expect(
      normalizeFields({
        value: { priority: "P1", name: "Call" },
        normalizers: { priority: normalizePriority },
      }),
    ).toEqual({ priority: "p1", name: "Call" });
  });

  it("passes non-objects through for the schema to reject", () => {
    expect(normalizeFields({ value: "nope", normalizers: { priority: normalizePriority } })).toBe("nope");
  });
});
