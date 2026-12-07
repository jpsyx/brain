import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { buildSandboxEnv, createSandbox } from "./sandbox.ts";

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

describe("createSandbox isolation", () => {
  const BRAIN = join(process.cwd(), "..", "target/release/brain");
  const MODEL = { provider: "ollama", id: "inkling-2-mini" } as const;
  const noop = (): void => {};

  it("points the agenda markdown directory inside the sandbox", { skip: !existsSync(BRAIN) }, () => {
    const sandbox = createSandbox({ brainBin: BRAIN, model: MODEL });
    try {
      const agenda = join(sandbox.root, "..", "agenda");
      const configured = execFileSync(BRAIN, ["-w", "scratch", "env", "get", "agenda_markdown_dir"], {
        cwd: sandbox.root,
        env: sandbox.env,
      })
        .toString()
        .trim();
      expect(realpathSync(configured)).toBe(realpathSync(agenda));
    } finally {
      sandbox.dispose();
    }
  });

  it("restores the whole home, not only the workspace folder", () => {
    const parent = mkdtempSync(join(tmpdir(), "pigeon-eval-test-"));
    const sandbox = createSandbox({ brainBin: BRAIN, model: MODEL, today: new Date(), parentDir: parent, run: noop });
    try {
      const home = join(sandbox.root, "..");
      mkdirSync(join(home, ".cache/brain/workspaces/x"), { recursive: true });
      writeFileSync(join(home, ".cache/brain/workspaces/x/state.db"), "leftover");
      writeFileSync(join(sandbox.root, "extra.md"), "leftover");
      sandbox.restore();
      expect(existsSync(join(home, ".cache/brain/workspaces/x/state.db"))).toBe(false);
      expect(existsSync(join(sandbox.root, "extra.md"))).toBe(false);
    } finally {
      sandbox.dispose();
      rmSync(parent, { recursive: true, force: true });
    }
  });

  it("removes its temporary folder when setup fails", () => {
    const parent = mkdtempSync(join(tmpdir(), "pigeon-eval-test-"));
    try {
      expect(() =>
        createSandbox({
          brainBin: BRAIN,
          model: MODEL,
          parentDir: parent,
          run: () => {
            throw new Error("seed failed");
          },
        }),
      ).toThrow("seed failed");
      expect(readdirSync(parent)).toEqual([]);
    } finally {
      rmSync(parent, { recursive: true, force: true });
    }
  });
});
