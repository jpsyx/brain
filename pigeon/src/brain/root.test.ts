import { describe, expect, it } from "vitest";
import { resolveWorkspaceRoot } from "./root.ts";

describe("resolveWorkspaceRoot", () => {
  it("uses the root brain launched with", () => {
    expect(resolveWorkspaceRoot({ env: { BRAIN_ROOT: "/brain" }, cwd: "/brain/areas" })).toBe(
      "/brain",
    );
  });

  it("falls back to the session directory", () => {
    expect(resolveWorkspaceRoot({ env: {}, cwd: "/here" })).toBe("/here");
    expect(resolveWorkspaceRoot({ env: { BRAIN_ROOT: "" }, cwd: "/here" })).toBe("/here");
  });
});
