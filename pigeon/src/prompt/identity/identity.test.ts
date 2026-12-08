import { describe, expect, it } from "vitest";
import { TOOL_NAMES } from "../../tools/names.ts";
import { PIGEON_PREAMBLE, PIGEON_RULES } from "./identity.ts";

describe("Pigeon's standing prompt", () => {
  it("says it is an assistant for notes and tasks, not a programmer", () => {
    expect(PIGEON_PREAMBLE).toContain("Pigeon");
    expect(PIGEON_PREAMBLE).toContain("not a programmer");
  });

  it("names every tool, so the rules and the tools cannot drift apart", () => {
    Object.values(TOOL_NAMES).forEach((name) => {
      expect(PIGEON_RULES).toContain(name);
    });
  });

  it("stays small: it is paid for on every model call", () => {
    expect(PIGEON_PREAMBLE.length + PIGEON_RULES.length).toBeLessThan(2600);
  });

  it("tells the model to hand dates to tools instead of computing them", () => {
    expect(PIGEON_RULES).toContain("next friday");
    expect(PIGEON_RULES).toContain("Never work one out yourself");
  });

  it("sends the open-project count to the facts, not to a tool call", () => {
    expect(PIGEON_RULES).not.toContain("Projects and their counts");
    expect(PIGEON_RULES).toContain("The open project and task counts are in the facts");
  });

  it("tells the model to search one distinctive word, since every word must share a line", () => {
    expect(PIGEON_RULES).toContain("one distinctive word");
    expect(PIGEON_RULES).toContain("every word must be on one line");
  });
});
