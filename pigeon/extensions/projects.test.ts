import { describe, expect, it } from "vitest";
import type { BrainRunner } from "../src/brain/runBrain/runBrain.ts";
import { createFakePi } from "../src/testing/createFakePi.ts";
import { createProjectsExtension } from "./projects.ts";

describe("the projects extension", () => {
  it("registers list_projects and runs it through brain", async () => {
    const pi = createFakePi();
    const calls: string[][] = [];
    const run: BrainRunner = async (args) => {
      calls.push([...args]);
      return { stdout: '{"total":0,"open":0,"by_status":{},"projects":[]}', stderr: "", code: 0 };
    };
    createProjectsExtension({
      createRunner: () => {
        return run;
      },
    })(pi.api);

    expect(pi.tools[0]?.name).toBe("list_projects");
    const result = await pi.tools[0]?.execute("c1", {}, undefined, undefined, { cwd: "/w" });
    expect(calls).toEqual([["project", "list", "--json"]]);
    expect(result?.content[0]?.text).toBe("0 projects, 0 open.");
  });
});
