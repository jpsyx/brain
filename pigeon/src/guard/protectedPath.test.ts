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

  it("tolerates a root with a trailing slash", () => {
    expect(findProtection({ root: "/workspace/", path: "tasks/tasks.csv" })).toContain("tasks_add");
  });
});
