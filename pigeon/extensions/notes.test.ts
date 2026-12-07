import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createRootResolver } from "../src/brain/root.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import { createNotesExtension } from "./notes.ts";

describe("the notes extension", () => {
  let root = "";

  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "pigeon-notes-ext-"));
    mkdirSync(join(root, "areas"), { recursive: true });
    writeFileSync(join(root, "areas/log.md"), "first\n");
  });

  afterEach(() => {
    rmSync(root, { recursive: true, force: true });
  });

  function setup() {
    const pi = createFakePi();
    const calls: string[][] = [];
    const run: BrainRunner = async (args) => {
      calls.push([...args]);
      return { stdout: '{"query":"x","total":0,"truncated":false,"hits":[]}', stderr: "", code: 0 };
    };
    createNotesExtension({
      createRunner: () => {
        return run;
      },
      resolveRoot: () => {
        return root;
      },
    })(pi.api);
    return { pi, calls };
  }

  it("registers search_notes and append_note", () => {
    expect(
      setup().pi.tools.map((tool) => {
        return tool.name;
      }),
    ).toEqual(["search_notes", "append_note"]);
  });

  it("searches through brain", async () => {
    const { pi, calls } = setup();
    const result = await pi.tools[0]?.execute("c1", { query: "x" }, undefined, undefined, { cwd: root });
    expect(calls).toEqual([["search", "--json", "--limit=20", "--", "x"]]);
    expect(result?.content[0]?.text).toContain('No note mentions "x"');
  });

  it("appends inside the workspace root", async () => {
    const { pi } = setup();
    const result = await pi.tools[1]?.execute(
      "c2",
      { path: "areas/log.md", text: "second" },
      undefined,
      undefined,
      { cwd: join(root, "areas") },
    );
    expect(readFileSync(join(root, "areas/log.md"), "utf8")).toBe("first\nsecond\n");
    expect(result?.content[0]?.text).toBe("Appended 1 line to areas/log.md");
  });

  it("resolves a workspace-relative path against the root brain reports when started in a subfolder", async () => {
    const pi = createFakePi();
    const resolveRoot = createRootResolver({
      env: {},
      askBrain: (cwd) => {
        return cwd.startsWith(root) ? root : undefined;
      },
    });
    createNotesExtension({
      createRunner: () => {
        return async () => {
          return { stdout: "", stderr: "", code: 0 };
        };
      },
      resolveRoot,
    })(pi.api);
    const result = await pi.tools[1]?.execute(
      "c3",
      { path: "areas/log.md", text: "third" },
      undefined,
      undefined,
      { cwd: join(root, "areas") },
    );
    expect(readFileSync(join(root, "areas/log.md"), "utf8")).toBe("first\nthird\n");
    expect(result?.content[0]?.text).toBe("Appended 1 line to areas/log.md");
  });
});
