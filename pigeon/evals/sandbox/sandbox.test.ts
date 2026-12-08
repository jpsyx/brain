import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { makeSandboxEnvFromBaseEnv, createSandbox } from "./sandbox.ts";

describe("makeSandboxEnvFromBaseEnv", () => {
  const base = {
    PATH: "/usr/bin",
    HOME: "/real/home",
    LANG: "en_US.UTF-8",
    LC_ALL: "C",
    TERM: "xterm",
    TMPDIR: "/var/tmp",
    TZ: "UTC",
    OLLAMA_API_KEY: "secret",
    AWS_SECRET_ACCESS_KEY: "leak",
    GITHUB_TOKEN: "leak",
    XDG_CACHE_HOME: "/real/cache",
    XDG_DATA_HOME: "/real/data",
    XDG_STATE_HOME: "/real/state",
    BRAIN_WORKSPACE: "real",
    PIGEON_HOME: "/real/pigeon",
    PI_CODING_AGENT_DIR: "/real/pi",
  };
  const build = (provider: "ollama" | "ollama-cloud") => {
    return makeSandboxEnvFromBaseEnv({
      base,
      home: "/tmp/sbx/home",
      pigeonHome: "/tmp/sbx/pigeon-home",
      brainBin: "/repo/target/release/brain",
      provider,
    });
  };
  const env = build("ollama");

  it("moves every home and cache so nothing real is touched", () => {
    expect(env["HOME"]).toBe("/tmp/sbx/home");
    expect(env["XDG_CONFIG_HOME"]).toBe("/tmp/sbx/home/.config");
    expect(env["XDG_CACHE_HOME"]).toBe("/tmp/sbx/home/.cache");
    expect(env["XDG_DATA_HOME"]).toBe("/tmp/sbx/home/.local/share");
    expect(env["XDG_STATE_HOME"]).toBe("/tmp/sbx/home/.local/state");
    expect(env["PIGEON_HOME"]).toBe("/tmp/sbx/pigeon-home");
  });

  it("passes only an allowlist, so no other variable leaks in", () => {
    expect(env["AWS_SECRET_ACCESS_KEY"]).toBeUndefined();
    expect(env["GITHUB_TOKEN"]).toBeUndefined();
    expect(env["BRAIN_WORKSPACE"]).toBeUndefined();
    expect(env["PI_CODING_AGENT_DIR"]).toBeUndefined();
    expect(env["LANG"]).toBe("en_US.UTF-8");
    expect(env["LC_ALL"]).toBe("C");
    expect(env["TERM"]).toBe("xterm");
    expect(env["TMPDIR"]).toBe("/var/tmp");
    expect(env["TZ"]).toBe("UTC");
  });

  it("puts the brain under test first on the PATH", () => {
    expect(env["PATH"]).toBe("/repo/target/release:/usr/bin");
    expect(env["NO_COLOR"]).toBe("1");
  });

  it("passes the API key only to the cloud provider", () => {
    expect(env["OLLAMA_API_KEY"]).toBeUndefined();
    expect(build("ollama-cloud")["OLLAMA_API_KEY"]).toBe("secret");
  });
});

describe("createSandbox isolation", () => {
  const BRAIN = join(process.cwd(), "..", "target/release/brain");
  const MODEL = { provider: "ollama", id: "inkling-2-mini" } as const;
  const noop = (): void => {};

  it("points the agenda markdown directory inside the sandbox", { skip: !existsSync(BRAIN), timeout: 60_000 }, () => {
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

  it("resets the pigeon home between runs and regenerates the provider files", () => {
    const parent = mkdtempSync(join(tmpdir(), "pigeon-eval-test-"));
    const sandbox = createSandbox({ brainBin: BRAIN, model: MODEL, today: new Date(), parentDir: parent, run: noop });
    try {
      const pigeonHome = sandbox.env["PIGEON_HOME"] ?? "";
      writeFileSync(join(pigeonHome, "agent/sessions.json"), "leftover");
      writeFileSync(join(pigeonHome, "agent/models.json"), "corrupted");
      sandbox.restore();
      expect(existsSync(join(pigeonHome, "agent/sessions.json"))).toBe(false);
      expect(readFileSync(join(pigeonHome, "agent/models.json"), "utf8")).toContain("inkling-2-mini");
      expect(existsSync(join(pigeonHome, "agent/settings.json"))).toBe(true);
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
