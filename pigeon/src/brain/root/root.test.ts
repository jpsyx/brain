import { describe, expect, it } from "vitest";
import { askBrainForRoot, createRootResolver, rootedRunnerFactory, resolveWorkspaceRoot } from "./root.ts";

describe("resolveWorkspaceRoot", () => {
  it("uses the root brain launched with", () => {
    expect(resolveWorkspaceRoot({ env: { BRAIN_ROOT: "/brain" }, cwd: "/brain/areas" })).toBe(
      "/brain",
    );
  });

  it("asks brain for the workspace that contains the session directory", () => {
    const asked: string[] = [];
    const root = resolveWorkspaceRoot({
      env: {},
      cwd: "/brain/areas",
      askBrain: (cwd) => {
        asked.push(cwd);
        return "/brain";
      },
    });
    expect(root).toBe("/brain");
    expect(asked).toEqual(["/brain/areas"]);
  });

  it("falls back to the session directory when brain cannot say", () => {
    expect(resolveWorkspaceRoot({ env: {}, cwd: "/here" })).toBe("/here");
    expect(resolveWorkspaceRoot({ env: { BRAIN_ROOT: "" }, cwd: "/here", askBrain: () => undefined })).toBe(
      "/here",
    );
  });
});

describe("createRootResolver", () => {
  it("asks brain once per directory", () => {
    let calls = 0;
    const resolve = createRootResolver({
      env: {},
      askBrain: () => {
        calls += 1;
        return "/brain";
      },
    });
    expect(resolve("/brain/areas")).toBe("/brain");
    expect(resolve("/brain/areas")).toBe("/brain");
    expect(calls).toBe(1);
  });
});

describe("askBrainForRoot", () => {
  it("returns what the command prints when it is an absolute path", () => {
    expect(
      askBrainForRoot("/", { command: process.execPath, args: ["-e", "console.log('/some/root')"] }),
    ).toBe("/some/root");
  });

  it("returns undefined for a failure, a relative path, or no output", () => {
    const ask = (code: string) => {
      return askBrainForRoot("/", { command: process.execPath, args: ["-e", code] });
    };
    expect(ask("process.exit(1)")).toBeUndefined();
    expect(ask("console.log('relative/root')")).toBeUndefined();
    expect(ask("")).toBeUndefined();
    expect(askBrainForRoot("/", { command: "/no/such/brain-binary" })).toBeUndefined();
  });
});

describe("rootedRunnerFactory", () => {
  it("builds every runner at the resolved root, not the session directory", () => {
    const built: string[] = [];
    const factory = rootedRunnerFactory({
      resolveRoot: (cwd) => {
        return cwd.replace(/\/areas$/, "");
      },
      create: (root) => {
        built.push(root);
        return async () => {
          return { stdout: "", stderr: "", code: 0 };
        };
      },
    });
    factory("/brain/areas");
    expect(built).toEqual(["/brain"]);
  });
});
