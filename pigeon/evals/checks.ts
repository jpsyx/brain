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

const NUMBER_WORDS = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];

/**
 * Whether an answer states exactly this count, as a digit or a number word.
 * Digits inside larger numbers, dates, decimals, or identifiers do not count.
 *
 * @param answer The agent's answer.
 * @param count The expected count, 0 to 10 for the word form.
 * @returns True when the count appears on its own.
 */
export function mentionsCount(answer: string, count: number): boolean {
  const digit = new RegExp(`(?<![\\w.,/:-])${count}(?![\\w/:-]|[.,]\\d)`);
  const word = NUMBER_WORDS[count];
  return digit.test(answer) || (word !== undefined && new RegExp(`\\b${word}\\b`, "i").test(answer));
}

/**
 * Splits one CSV line into fields, honoring double quotes.
 *
 * @param line The line.
 * @returns The fields.
 */
export function parseCsvLine(line: string): string[] {
  const fields: string[] = [];
  let field = "";
  let quoted = false;
  for (let index = 0; index < line.length; index += 1) {
    const char = line.charAt(index);
    if (quoted) {
      if (char === '"' && line.charAt(index + 1) === '"') {
        field += '"';
        index += 1;
      } else if (char === '"') {
        quoted = false;
      } else {
        field += char;
      }
    } else if (char === '"') {
      quoted = true;
    } else if (char === ",") {
      fields.push(field);
      field = "";
    } else {
      field += char;
    }
  }
  fields.push(field);
  return fields;
}

/**
 * Whether a task row carries a marker in its type column (`work|mit`).
 *
 * @param row The CSV line.
 * @param marker The marker, such as `mit`.
 * @returns True when the type column lists it.
 */
export function hasTaskType(row: string, marker: string): boolean {
  const type = parseCsvLine(row)[3] ?? "";
  return type
    .toLowerCase()
    .split("|")
    .includes(marker.toLowerCase());
}

/**
 * The task file's lines as they stand now, for before and after comparison.
 *
 * @param root The workspace root.
 * @returns The task files' text by workspace path.
 */
export function snapshotTaskFiles(root: string): Record<string, string> {
  const snapshot: Record<string, string> = {};
  ["tasks/tasks.csv", "tasks/habits.csv"].forEach((path) => {
    const text = noteText(root, path);
    if (text !== "") {
      snapshot[path] = text;
    }
  });
  return snapshot;
}
