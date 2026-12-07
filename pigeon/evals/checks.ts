import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

/**
 * The first line of the task file that matches, or an empty string.
 *
 * @param root The workspace root.
 * @param pattern What the row must match, usually part of the task's name.
 * @returns The CSV line.
 */
export function taskRow(root: string, pattern: RegExp): string {
  const path = join(root, "tasks/tasks.csv");
  if (!existsSync(path)) {
    return "";
  }
  return (
    readFileSync(path, "utf8")
      .split("\n")
      .find((line) => {
        return pattern.test(line);
      }) ?? ""
  );
}

/**
 * A note's text, or an empty string when it does not exist.
 *
 * @param root The workspace root.
 * @param path The note's path inside the workspace.
 * @returns The text.
 */
export function noteText(root: string, path: string): string {
  const full = join(root, path);
  return existsSync(full) ? readFileSync(full, "utf8") : "";
}
