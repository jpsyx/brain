import { Type } from "typebox";
import type { Static } from "typebox";
import { describe, expect, it } from "vitest";
import { stringEnum } from "./stringEnum.ts";

describe("stringEnum", () => {
  it("emits a plain string enum with its description", () => {
    expect(stringEnum(["p0", "p1"], { description: "Priority." })).toEqual({
      type: "string",
      enum: ["p0", "p1"],
      description: "Priority.",
    });
  });

  it("types an optional field as the union of its values", () => {
    const schema = Type.Object({ view: Type.Optional(stringEnum(["today", "all"])) });
    const empty: Static<typeof schema> = {};
    const today: Static<typeof schema> = { view: "today" };
    expect([empty, today]).toEqual([{}, { view: "today" }]);
  });
});
