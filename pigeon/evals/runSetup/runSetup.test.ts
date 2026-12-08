import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { loadPrevious, parseOnly, savePathFor } from "./runSetup.ts";

describe("parseOnly", () => {
  const known = ["a", "b", "c"];
  it("returns every id when no filter is given", () => {
    expect(parseOnly({ only: undefined, known })).toEqual({ ids: known });
  });
  it("keeps the requested ids", () => {
    expect(parseOnly({ only: "b,a", known })).toEqual({ ids: ["b", "a"] });
  });
  it("names every unknown id", () => {
    expect(parseOnly({ only: "a,typo,nope", known })).toEqual({ error: expect.stringContaining("typo, nope") });
  });
  it("rejects an empty filter", () => {
    expect(parseOnly({ only: "", known })).toHaveProperty("error");
  });
});

describe("savePathFor", () => {
  it("flattens the model ref into one file name", () => {
    expect(savePathFor({ dir: "/x/results", model: "ollama-cloud/inkling-2-small" })).toBe(
      "/x/results/ollama-cloud__inkling-2-small.json",
    );
  });
});

describe("loadPrevious", () => {
  const withFile = (text: string | undefined, check: (path: string, warnings: string[]) => void): void => {
    const dir = mkdtempSync(join(tmpdir(), "pigeon-prev-"));
    try {
      const path = join(dir, "p.json");
      if (text !== undefined) {
        writeFileSync(path, text);
      }
      check(path, []);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  };
  it("is absent without a file, silently", () => {
    withFile(undefined, (path, warnings) => {
      expect(loadPrevious({ path, warn: (m) => warnings.push(m) })).toBeUndefined();
      expect(warnings).toEqual([]);
    });
  });
  it("reads a valid file", () => {
    withFile('{"model":"m","passRate":1}', (path, warnings) => {
      expect(loadPrevious({ path, warn: (m) => warnings.push(m) })).toMatchObject({ model: "m" });
    });
  });
  it("treats a corrupt file as absent and warns", () => {
    withFile("{not json", (path, warnings) => {
      expect(loadPrevious({ path, warn: (m) => warnings.push(m) })).toBeUndefined();
      expect(warnings).toHaveLength(1);
    });
  });
  it("treats a non-object as absent and warns", () => {
    withFile("[1]", (path, warnings) => {
      expect(loadPrevious({ path, warn: (m) => warnings.push(m) })).toBeUndefined();
      expect(warnings).toHaveLength(1);
    });
  });
});
