import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const PIGEON_DIR = join(dirname(fileURLToPath(import.meta.url)), "..");
const THIS_FILE = fileURLToPath(import.meta.url);

/**
 * Terms that would mean something belonging to one workspace, one person, or
 * one machine leaked into Pigeon. Pigeon knows nothing about any workspace's
 * own extensions or skills.
 */
const FORBIDDEN = ["alice", "~/brain/", "/users/", "ava-", "zotero", "notion", "downloads"] as const;

function _files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) {
      return name === "node_modules" || name === "results" ? [] : _files(path);
    }
    return /\.(ts|md|json)$/.test(name) ? [path] : [];
  });
}

describe("Pigeon stays generic", () => {
  it("names nothing that belongs to one workspace or one machine", () => {
    const offenders = ["src", "extensions", "evals"]
      .flatMap((dir) => {
        return _files(join(PIGEON_DIR, dir));
      })
      .filter((path) => {
        return path !== THIS_FILE;
      })
      .flatMap((path) => {
        const text = readFileSync(path, "utf8").toLowerCase();
        return FORBIDDEN.filter((term) => {
          return text.includes(term);
        }).map((term) => {
          return `${relative(PIGEON_DIR, path)}: ${term}`;
        });
      });
    expect(offenders).toEqual([]);
  });
});
