import { describe, expect, it } from "vitest";
import { findProtection } from "./findProtection.ts";

const ROOT = "/workspace";
function _at(path: string): string | undefined {
  return findProtection({ root: ROOT, path });
}

describe("findProtection", () => {
  it("protects the task files and names the tools to use instead", () => {
    expect(_at("tasks/tasks.csv")).toContain("add_tasks");
    expect(_at("/workspace/tasks/habits.csv")).toContain("update_task");
    expect(_at("@tasks/tasks.csv")).toContain("complete_task");
  });

  it("protects derived lookup files anywhere in the workspace", () => {
    expect(_at("projects/projects-lookup.csv")).toContain("brain reindex");
    expect(_at("resources/anything-lookup.csv")).toContain("brain reindex");
  });

  it("protects the generated workspace instructions and skills", () => {
    expect(_at("AGENTS.md")).toContain("brain skills sync");
    expect(_at(".agents/skills/todo/SKILL.md")).toContain("brain skills sync");
    expect(_at(".claude/skills/todo/SKILL.md")).toContain("brain skills sync");
    expect(_at(".brain/hooks/anything.py")).toContain("brain skills sync");
  });

  it("leaves ordinary notes alone", () => {
    expect(_at("areas/home/car-maintenance.md")).toBeUndefined();
    expect(_at("projects/work__launch-newsletter/README.md")).toBeUndefined();
    expect(_at("tasks/notes-about-tasks.md")).toBeUndefined();
    expect(_at("areas/AGENTS.md")).toBeUndefined();
    expect(_at("scratch.md")).toBeUndefined();
  });

  it("has no opinion about paths outside the workspace", () => {
    expect(_at("/somewhere/else/tasks/tasks.csv")).toBeUndefined();
    expect(_at("../sibling/AGENTS.md")).toBeUndefined();
  });

  it("sees through dot segments, redundant separators, and traversal", () => {
    expect(_at("./tasks/tasks.csv")).toContain("add_tasks");
    expect(_at("tasks//tasks.csv")).toContain("add_tasks");
    expect(_at("areas/../tasks/tasks.csv")).toContain("add_tasks");
    expect(_at("tasks/sub/../tasks.csv")).toContain("add_tasks");
    expect(_at("/workspace/areas/../../workspace/AGENTS.md")).toContain("brain skills sync");
    expect(_at("@./AGENTS.md")).toContain("brain skills sync");
    expect(_at(".agents/")).toContain("brain skills sync");
    expect(_at(".agents")).toContain("brain skills sync");
  });

  it("does not let a traversal escape into a protected path of another root", () => {
    expect(_at("../workspace-other/tasks/tasks.csv")).toBeUndefined();
    expect(_at("/workspace-other/AGENTS.md")).toBeUndefined();
  });

  it("does not over-match look-alike names", () => {
    expect(_at(".agentsfoo/x.md")).toBeUndefined();
    expect(_at(".claude/settings.json")).toBeUndefined();
    expect(_at("..tasks/tasks.csv")).toBeUndefined();
  });

  it("protects every brain-managed file under tasks/ except markdown notes", () => {
    ["SCHEMA.json", ".tasks_next_id", ".habits_next_id", ".monthly_triage.json", ".streaks/run.json", "sub/data.csv"].forEach((name) => {
      expect(_at(`tasks/${name}`)).toContain("add_tasks");
    });
    expect(_at("tasks/notes.md")).toBeUndefined();
    expect(_at("tasks/sub/idea.md")).toBeUndefined();
  });

  it("protects the opencode plugin, CLAUDE.md, and config json", () => {
    expect(_at(".opencode/plugins/brain.js")).toContain("brain skills sync");
    expect(_at(".opencode/skills/x/SKILL.md")).toContain("brain skills sync");
    expect(_at("CLAUDE.md")).toContain("brain skills sync");
    expect(_at(".config/config.json")).toContain("brain config set");
    expect(_at(".config/personalization.json")).toContain("brain config set");
    expect(_at(".config/extensions/workspace.md")).toBeUndefined();
    expect(_at(".opencode/other.js")).toBeUndefined();
    expect(_at("areas/CLAUDE.md")).toBeUndefined();
  });

  it("matches case-insensitively on darwin and win32 only", () => {
    const on = (platform: NodeJS.Platform, path: string): string | undefined => {
      return findProtection({ root: ROOT, path, platform });
    };
    expect(on("darwin", "Tasks/Tasks.CSV")).toContain("add_tasks");
    expect(on("win32", "agents.MD")).toContain("brain skills sync");
    expect(on("linux", "agents.md")).toBeUndefined();
    expect(on("win32", "agents.md")).toContain("brain skills sync");
    expect(on("darwin", ".Agents/x")).toContain("brain skills sync");
    expect(on("linux", "Tasks/Tasks.CSV")).toBeUndefined();
    expect(on("linux", ".Agents/x")).toBeUndefined();
  });

  it("tolerates a root with a trailing slash", () => {
    expect(findProtection({ root: "/workspace/", path: "tasks/tasks.csv" })).toContain("add_tasks");
  });

  it("folds case on the root as well as the path where the file system does", () => {
    const judge = (path: string, platform: NodeJS.Platform) => {
      return findProtection({ root: ROOT, path, platform });
    };
    expect(judge("/WORKSPACE/tasks/tasks.csv", "darwin")).toContain("add_tasks");
    expect(judge("/Workspace/Tasks/Habits.csv", "win32")).toContain("update_task");
    expect(judge("/WORKSPACE/tasks/tasks.csv", "linux")).toBeUndefined();
  });
});
