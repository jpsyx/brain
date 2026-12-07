import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import type { Summary } from "./report.ts";

/**
 * Resolves `--only` against the known scenario ids.
 *
 * @param only The raw flag value, if given.
 * @param known Every scenario id.
 * @returns The ids to run, or an error naming the unknown ones.
 */
export function parseOnly(only: string | undefined, known: readonly string[]): { ids: string[] } | { error: string } {
  if (only === undefined) {
    return { ids: [...known] };
  }
  const wanted = only
    .split(",")
    .map((id) => {
      return id.trim();
    })
    .filter((id) => {
      return id !== "";
    });
  if (wanted.length === 0) {
    return { error: `--only needs at least one scenario id. Known ids: ${known.join(", ")}` };
  }
  const unknown = wanted.filter((id) => {
    return !known.includes(id);
  });
  if (unknown.length > 0) {
    return { error: `unknown scenario id${unknown.length === 1 ? "" : "s"}: ${unknown.join(", ")}. Known ids: ${known.join(", ")}` };
  }
  return { ids: wanted };
}

/**
 * Where a model's summary is saved.
 *
 * @param dir The results directory.
 * @param model The model ref.
 * @returns The file path.
 */
export function savePathFor(dir: string, model: string): string {
  return join(dir, `${model.replace(/[^a-z0-9.-]+/gi, "__")}.json`);
}

/**
 * Loads the last saved summary. A missing, unreadable, or corrupt file is
 * treated as absent, so a bad file can never lose a finished run.
 *
 * @param path The saved file.
 * @param warn Called once with a message when the file exists but is unusable.
 * @returns The summary, or undefined.
 */
export function loadPrevious(path: string, warn: (message: string) => void): Summary | undefined {
  if (!existsSync(path)) {
    return undefined;
  }
  try {
    const parsed: unknown = JSON.parse(readFileSync(path, "utf8"));
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      throw new Error("not a summary object");
    }
    return parsed as Summary;
  } catch (error) {
    warn(`ignoring the previous results at ${path}: ${error instanceof Error ? error.message : String(error)}`);
    return undefined;
  }
}
