import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

/**
 * The first line of the task file that matches, or an empty string. A
 * scenario check calls it to read the task a run was meant to change.
 *
 * @param options The workspace root and what the row must match, usually
 *   part of the task's name.
 * @returns The CSV line.
 */
export function taskRow(options: { root: string; pattern: RegExp }): string {
  const { root, pattern } = options;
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
 * A note's text, or an empty string when it does not exist. A scenario check
 * calls it to read a note after a run.
 *
 * @param options The workspace root and the note's path inside it.
 * @returns The text.
 */
export function noteText(options: { root: string; path: string }): string {
  const { root, path } = options;
  const full = join(root, path);
  return existsSync(full) ? readFileSync(full, "utf8") : "";
}

const NUMBER_WORDS = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"] as const;

/**
 * Whether an answer states exactly this count, as a digit or a number word.
 * Digits inside larger numbers, dates, decimals, or identifiers do not count.
 *
 * @param options The agent's answer and the expected count, 0 to 10 for the
 *   word form.
 * @returns True when the count appears on its own.
 */
export function mentionsCount(options: { answer: string; count: number }): boolean {
  const { answer, count } = options;
  const digit = new RegExp(`(?<![\\w.,/:-])${count}(?![\\w/:-]|[.,]\\d)`);
  const word = NUMBER_WORDS[count];
  return digit.test(answer) || (word !== undefined && new RegExp(`\\b${word}\\b`, "i").test(answer));
}

/**
 * Splits one CSV line into fields, honoring double quotes. A scenario check
 * calls it to read one column of a task row.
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
 * @param options The CSV line and the marker, such as `mit`.
 * @returns True when the type column lists it.
 */
export function hasTaskType(options: { row: string; marker: string }): boolean {
  const { row, marker } = options;
  const type = parseCsvLine(row)[3] ?? "";
  return type
    .toLowerCase()
    .split("|")
    .includes(marker.toLowerCase());
}

/**
 * The task file's lines as they stand now. The runner takes one before each
 * run so a scenario check can compare the files before and after.
 *
 * @param root The workspace root.
 * @returns The task files' text by workspace path.
 */
export function snapshotTaskFiles(root: string): Record<string, string> {
  return Object.fromEntries(
    ["tasks/tasks.csv", "tasks/habits.csv"]
      .map((path): [string, string] => {
        return [path, noteText({ root, path })];
      })
      .filter(([, text]) => {
        return text !== "";
      }),
  );
}

const MONTHS = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const STATED_DATE =
  /\b(\d{4})-(\d{2})-(\d{2})\b|\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2})(?:st|nd|rd|th)?\b(?:,?\s+(\d{4})\b)?/gi;

/**
 * Every calendar date an answer states, in order, as `YYYY-MM-DD`. It reads
 * ISO dates and `Month D` forms; a month-day without a year takes the year
 * of `today`, or the next one when that would be more than six months back.
 * A bare weekday or day of the month is not a date.
 *
 * @param options The agent's answer and the date the sandbox was seeded
 *   around.
 * @returns The dates, in the order they appear.
 */
export function statedDates(options: { answer: string; today: Date }): string[] {
  const { answer, today } = options;
  return Array.from(answer.matchAll(STATED_DATE), (match) => {
    if (match[1] !== undefined) {
      return `${match[1]}-${match[2]}-${match[3]}`;
    }
    const month = MONTHS.indexOf((match[4] ?? "").toLowerCase());
    const day = Number(match[5]);
    const baseYear = match[6] === undefined ? today.getFullYear() : Number(match[6]);
    const year =
      match[6] === undefined && new Date(baseYear, month, day).getTime() < today.getTime() - 183 * 86_400_000
        ? baseYear + 1
        : baseYear;
    return `${year}-${String(month + 1).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
  });
}

/**
 * Whether the answer restates the stored date correctly: it states no date,
 * or the stored date is one of the dates it states (the old date in "from X
 * to Y", or an offered alternative, may appear beside it). An answer that
 * states only other dates is a confident wrong date and a miss, even when
 * the file is right.
 *
 * @param options The answer, the date stored in the workspace, and the seed
 *   date.
 * @returns True when the answer does not contradict the stored date.
 */
export function answerAgreesOnDate(options: { answer: string; stored: string; today: Date }): boolean {
  const dates = statedDates({ answer: options.answer, today: options.today });
  return dates.length === 0 || dates.includes(options.stored);
}
