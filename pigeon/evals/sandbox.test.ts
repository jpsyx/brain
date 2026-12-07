import { describe, expect, it } from "vitest";
import { buildSandboxEnv } from "./sandbox.ts";

describe("buildSandboxEnv", () => {
  const env = buildSandboxEnv({
    base: {
      PATH: "/usr/bin",
      HOME: "/real/home",
      OLLAMA_API_KEY: "kept",
      BRAIN_WORKSPACE: "real",
      BRAIN_ROOT: "/real/brain",
      PIGEON_HOME: "/real/pigeon",
      PI_CODING_AGENT_DIR: "/real/pi",
    },
    home: "/tmp/sbx/home",
    pigeonHome: "/tmp/sbx/pigeon-home",
    brainBin: "/repo/target/release/brain",
  });

  it("moves every home so nothing real is touched", () => {
    expect(env["HOME"]).toBe("/tmp/sbx/home");
    expect(env["XDG_CONFIG_HOME"]).toBe("/tmp/sbx/home/.config");
    expect(env["PIGEON_HOME"]).toBe("/tmp/sbx/pigeon-home");
  });

  it("drops anything that would select a real workspace or agent home", () => {
    expect(env["BRAIN_WORKSPACE"]).toBeUndefined();
    expect(env["BRAIN_ROOT"]).toBeUndefined();
    expect(env["PI_CODING_AGENT_DIR"]).toBeUndefined();
  });

  it("puts the brain under test first on the PATH and keeps provider keys", () => {
    expect(env["PATH"]).toBe("/repo/target/release:/usr/bin");
    expect(env["OLLAMA_API_KEY"]).toBe("kept");
    expect(env["NO_COLOR"]).toBe("1");
  });
});
