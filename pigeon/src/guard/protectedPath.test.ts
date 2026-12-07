import { describe, expect, it } from "vitest";
import { findProtection } from "./protectedPath.ts";

const ROOT = "/workspace";
const at = (path: string): string | undefined => {
  return findProtection({ root: ROOT, path });
};

describe("findProtection", () => {
  it("protects the task files and names the tools to use instead", () => {
    expect(at("tasks/tasks.csv")).toContain("tasks_add");
    expect(at("/workspace/tasks/habits.csv")).toContain("task_update");
    expect(at("@tasks/tasks.csv")).toContain("task_complete");
  });

  it("protects derived lookup files anywhere in the workspace", () => {
    expect(at("projects/projects-lookup.csv")).toContain("brain reindex");
    expect(at("resources/anything-lookup.csv")).toContain("brain reindex");
  });

  it("protects the generated workspace instructions and skills", () => {
    expect(at("AGENTS.md")).toContain("brain skills sync");
    expect(at(".agents/skills/todo/SKILL.md")).toContain("brain skills sync");
    expect(at(".claude/skills/todo/SKILL.md")).toContain("brain skills sync");
    expect(at(".brain/hooks/anything.py")).toContain("brain skills sync");
  });

  it("leaves ordinary notes alone", () => {
    expect(at("areas/home/car-maintenance.md")).toBeUndefined();
    expect(at("projects/work__launch-newsletter/README.md")).toBeUndefined();
    expect(at("tasks/notes-about-tasks.md")).toBeUndefined();
    expect(at("areas/AGENTS.md")).toBeUndefined();
    expect(at("scratch.md")).toBeUndefined();
  });

  it("has no opinion about paths outside the workspace", () => {
    expect(at("/somewhere/else/tasks/tasks.csv")).toBeUndefined();
    expect(at("../sibling/AGENTS.md")).toBeUndefined();
  });

  it("sees through dot segments, redundant separators, and traversal", () => {
    expect(at("./tasks/tasks.csv")).toContain("tasks_add");
    expect(at("tasks//tasks.csv")).toContain("tasks_add");
    expect(at("areas/../tasks/tasks.csv")).toContain("tasks_add");
    expect(at("tasks/sub/../tasks.csv")).toContain("tasks_add");
    expect(at("/workspace/areas/../../workspace/AGENTS.md")).toContain("brain skills sync");
    expect(at("@./AGENTS.md")).toContain("brain skills sync");
    expect(at(".agents/")).toContain("brain skills sync");
    expect(at(".agents")).toContain("brain skills sync");
  });

  it("does not let a traversal escape into a protected path of another root", () => {
    expect(at("../workspace-other/tasks/tasks.csv")).toBeUndefined();
    expect(at("/workspace-other/AGENTS.md")).toBeUndefined();
  });

  it("does not over-match look-alike names", () => {
    expect(at(".agentsfoo/x.md")).toBeUndefined();
    expect(at(".claude/settings.json")).toBeUndefined();
    expect(at("..tasks/tasks.csv")).toBeUndefined();
  });

  it("protects every brain-managed file under tasks/ except markdown notes", () => {
    for (const name of ["SCHEMA.json", ".tasks_next_id", ".habits_next_id", ".monthly_triage.json", ".streaks/run.json", "sub/data.csv"]) {
      expect(at(`tasks/${name}`)).toContain("tasks_add");
    }
    expect(at("tasks/notes.md")).toBeUndefined();
    expect(at("tasks/sub/idea.md")).toBeUndefined();
  });

  it("protects the opencode plugin, CLAUDE.md, and config json", () => {
    expect(at(".opencode/plugins/brain.js")).toContain("brain skills sync");
    expect(at(".opencode/skills/x/SKILL.md")).toContain("brain skills sync");
    expect(at("CLAUDE.md")).toContain("brain skills sync");
    expect(at(".config/config.json")).toContain("brain config set");
    expect(at(".config/personalization.json")).toContain("brain config set");
    expect(at(".config/extensions/workspace.md")).toBeUndefined();
    expect(at(".opencode/other.js")).toBeUndefined();
    expect(at("areas/CLAUDE.md")).toBeUndefined();
  });

  it("matches case-insensitively on darwin and win32 only", () => {
    const on = (platform: NodeJS.Platform, path: string): string | undefined => {
      return findProtection({ root: ROOT, path, platform });
    };
    expect(on("darwin", "Tasks/Tasks.CSV")).toContain("tasks_add");
    expect(on("win32", "agents.MD")).toContain("brain skills sync");
    expect(on("linux", "agents.md")).toBeUndefined();
    expect(on("win32", "agents.md")).toContain("brain skills sync");
    expect(on("darwin", ".Agents/x")).toContain("brain skills sync");
    expect(on("linux", "Tasks/Tasks.CSV")).toBeUndefined();
    expect(on("linux", ".Agents/x")).toBeUndefined();
  });

  it("tolerates a root with a trailing slash", () => {
    expect(findProtection({ root: "/workspace/", path: "tasks/tasks.csv" })).toContain("tasks_add");
  });

  it("folds case on the root as well as the path where the file system does", () => {
    const judge = (path: string, platform: NodeJS.Platform) => {
      return findProtection({ root: ROOT, path, platform });
    };
    expect(judge("/WORKSPACE/tasks/tasks.csv", "darwin")).toContain("tasks_add");
    expect(judge("/Workspace/Tasks/Habits.csv", "win32")).toContain("task_update");
    expect(judge("/WORKSPACE/tasks/tasks.csv", "linux")).toBeUndefined();
  });
});
