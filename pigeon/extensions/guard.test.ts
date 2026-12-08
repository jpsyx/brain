import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createRootResolver } from "../src/brain/root/root.ts";
import { createFakePi } from "../src/testing/createFakePi.ts";
import { createGuardExtension } from "./guard.ts";

function _setup() {
  const pi = createFakePi();
  createGuardExtension({
    getRootFromCwd: () => {
      return "/workspace";
    },
  })(pi.api);
  return pi;
}

function _call(toolName: string, input: unknown) {
  return { type: "tool_call", toolCallId: "c1", toolName, input };
}

describe("the guard extension", () => {
  it("blocks a hand edit of the task file and says what to use", async () => {
    const [result] = await _setup().emit(
      "tool_call",
      _call("edit", { path: "tasks/tasks.csv", edits: [] }),
      { cwd: "/workspace" },
    );
    expect(result).toEqual({
      block: true,
      reason: expect.stringContaining("Task files are never edited by hand"),
    });
  });

  it("blocks a write to generated skills", async () => {
    const [result] = await _setup().emit(
      "tool_call",
      _call("write", { path: ".agents/skills/todo/SKILL.md", content: "x" }),
      { cwd: "/workspace" },
    );
    expect(result).toMatchObject({ block: true });
  });

  it("lets ordinary notes, other tools, and paths outside the workspace through", async () => {
    const pi = _setup();
    expect(
      await pi.emit("tool_call", _call("edit", { path: "areas/home/car.md", edits: [] }), { cwd: "/workspace" }),
    ).toEqual([undefined]);
    expect(
      await pi.emit("tool_call", _call("bash", { command: "ls tasks" }), { cwd: "/workspace" }),
    ).toEqual([undefined]);
    expect(
      await pi.emit("tool_call", _call("write", { path: "/elsewhere/out.md", content: "x" }), { cwd: "/workspace" }),
    ).toEqual([undefined]);
  });

  it("judges a relative path from the session directory, not the workspace root", async () => {
    const pi = _setup();
    const cwd = "/workspace/tasks";
    for (const path of ["tasks.csv", "../tasks/tasks.csv", "./habits.csv"]) {
      for (const tool of ["edit", "write"]) {
        const [result] = await pi.emit("tool_call", _call(tool, { path, content: "x", edits: [] }), { cwd });
        expect(result, `${tool} ${path}`).toMatchObject({ block: true });
      }
    }
    const [other] = await pi.emit("tool_call", _call("write", { path: "notes.md", content: "x" }), { cwd });
    expect(other).toBeUndefined();
  });

  it("only guards the tools that write", async () => {
    const pi = _setup();
    for (const tool of ["read", "grep", "find", "ls", "bash"]) {
      const [result] = await pi.emit("tool_call", _call(tool, { path: "tasks/tasks.csv" }), { cwd: "/workspace" });
      expect(result, tool).toBeUndefined();
    }
  });

  describe("with real files", () => {
    let dir = "";

    beforeEach(() => {
      dir = realpathSync(mkdtempSync(join(tmpdir(), "pigeon-guard-")));
      mkdirSync(join(dir, "tasks"));
      writeFileSync(join(dir, "tasks/tasks.csv"), "id\n");
      mkdirSync(join(dir, "areas"));
    });

    afterEach(() => {
      rmSync(dir, { recursive: true, force: true });
    });

    it("blocks a write through a symlink that points at a protected file", async () => {
      symlinkSync(join(dir, "tasks/tasks.csv"), join(dir, "areas/alias.md"));
      symlinkSync(join(dir, "tasks"), join(dir, "areas/dir"));
      const pi = createFakePi();
      createGuardExtension({ getRootFromCwd: () => dir })(pi.api);
      for (const path of ["areas/alias.md", "areas/dir/tasks.csv", "areas/dir/new.csv"]) {
        const [result] = await pi.emit("tool_call", _call("write", { path, content: "x" }), { cwd: dir });
        expect(result, path).toMatchObject({ block: true });
      }
    });
  });

  it("expands a tilde and a file URL the way pi does before judging", async () => {
    const pi = createFakePi();
    createGuardExtension({
      getRootFromCwd: () => "/home/tester/ws",
      homeDir: () => "/home/tester",
    })(pi.api);
    const paths = [
      "~/ws/tasks/tasks.csv",
      "@~/ws/tasks/tasks.csv",
      "file:///home/tester/ws/tasks/tasks.csv",
      "file:///home/tester/ws/tasks/%74asks.csv",
    ];
    for (const path of paths) {
      const [result] = await pi.emit("tool_call", _call("write", { path, content: "x" }), { cwd: "/elsewhere" });
      expect(result, path).toMatchObject({ block: true });
    }
    const [home] = await pi.emit("tool_call", _call("write", { path: "~", content: "x" }), { cwd: "/elsewhere" });
    expect(home).toBeUndefined();
  });

  it("is not fooled by letter case on a case-insensitive platform", async () => {
    const pi = createFakePi();
    createGuardExtension({ getRootFromCwd: () => "/workspace", platform: "darwin" })(pi.api);
    const [result] = await pi.emit("tool_call", _call("write", { path: "/WORKSPACE/Tasks/tasks.csv", content: "x" }), {
      cwd: "/workspace",
    });
    expect(result).toMatchObject({ block: true });
  });
});

describe("the guard extension started inside a workspace subfolder", () => {
  const pi = createFakePi();
  const getRootFromCwd = createRootResolver({
    env: {},
    askBrain: ({ cwd }) => {
      return cwd.startsWith("/workspace") ? "/workspace" : undefined;
    },
  });
  createGuardExtension({ getRootFromCwd })(pi.api);

  it("blocks a path that climbs back to the task file", async () => {
    const [result] = await pi.emit(
      "tool_call",
      _call("edit", { path: "../tasks/tasks.csv", edits: [] }),
      { cwd: "/workspace/areas" },
    );
    expect(result).toMatchObject({ block: true });
  });

  it("still lets an ordinary note in the subfolder through", async () => {
    expect(
      await pi.emit("tool_call", _call("edit", { path: "home/car.md", edits: [] }), {
        cwd: "/workspace/areas",
      }),
    ).toEqual([undefined]);
  });
});
