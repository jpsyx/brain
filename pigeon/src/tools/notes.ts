import { appendFile, readFile, stat } from "node:fs/promises";
import { isAbsolute, relative, resolve, sep } from "node:path";
import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure } from "../brain/runBrain.ts";
import type { BrainRunner } from "../brain/runBrain.ts";
import { parseSearchReport } from "../brain/shapes.ts";
import { findProtection } from "../guard/protectedPath.ts";
import { TOOL_NAMES } from "./names.ts";

const DEFAULT_SEARCH_LIMIT = 20;
const MAX_SEARCH_LIMIT = 50;

export const searchNotesSchema = Type.Object({
  query: Type.String({
    description:
      'One to three distinctive words, for example "oil change". Every word must appear on the same line, or in the file name.',
  }),
  limit: Type.Optional(
    Type.Integer({ minimum: 1, maximum: MAX_SEARCH_LIMIT, description: "How many matches to return. Default 20." }),
  ),
});
export type SearchNotesParams = Static<typeof searchNotesSchema>;

export const appendNoteSchema = Type.Object({
  path: Type.String({ description: "The note's path inside the workspace, as notes_search printed it." }),
  text: Type.String({ description: "The line or lines to add at the end of the note." }),
});
export type AppendNoteParams = Static<typeof appendNoteSchema>;

/**
 * Finds notes by content and by path.
 *
 * @param run The runner bound to the workspace.
 * @param params The query.
 * @returns Matching lines with their paths.
 */
export async function searchNotes(run: BrainRunner, params: SearchNotesParams): Promise<string> {
  const terms = params.query.split(/\s+/).filter((term) => {
    return term !== "";
  });
  if (terms.length === 0) {
    throw new Error("Give one to three words to search for.");
  }
  const asked = Number.isNaN(params.limit) ? undefined : params.limit;
  const limit = Math.min(
    MAX_SEARCH_LIMIT,
    Math.max(1, Math.trunc(asked ?? DEFAULT_SEARCH_LIMIT)),
  );
  const result = await run(["search", "--json", `--limit=${limit}`, "--", ...terms]);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  const report = parseSearchReport(result.stdout);
  if (report === undefined) {
    throw new Error("The search ran, but its reply could not be read. Try again with different words.");
  }
  if (report.hits.length === 0) {
    return `No note mentions "${terms.join(" ")}". Try fewer or different words.`;
  }
  const lines = report.hits.map((hit) => {
    return hit.line === null
      ? `${hit.path} (the file name matches)`
      : `${hit.path}:${hit.line}: ${hit.text ?? ""}`;
  });
  if (report.truncated) {
    lines.push(`(Showing ${report.hits.length} of ${report.total}. Add a word to narrow it.)`);
  }
  return lines.join("\n");
}

/**
 * Where a note path points, as an absolute path and relative to the root.
 *
 * @param options The workspace root and the path the model gave.
 * @returns Both forms of the path.
 */
export function resolveNote(options: { root: string; path: string }): {
  absolute: string;
  relative: string;
} {
  const absolute = resolve(options.root, options.path.trim().replace(/^@/, ""));
  return { absolute, relative: relative(options.root, absolute).split(sep).join("/") };
}

/**
 * Appends text to the end of an existing note inside the workspace. It never
 * creates a note: choosing where a new note belongs is judgement, not a
 * mechanical step.
 *
 * @param options The workspace root, the note, and the text.
 * @returns What was appended.
 */
export async function appendNote(options: {
  root: string;
  path: string;
  text: string;
}): Promise<string> {
  const note = resolveNote(options);
  if (note.relative === "" || note.relative.startsWith("..") || isAbsolute(note.relative)) {
    throw new Error(`${TOOL_NAMES.noteAppend} only writes inside the workspace.`);
  }
  const protection = findProtection({ root: options.root, path: note.absolute });
  if (protection !== undefined) {
    throw new Error(protection);
  }
  const addition = options.text.replace(/\s+$/, "");
  if (addition.trim() === "") {
    throw new Error("Give the text to append.");
  }
  const info = await stat(note.absolute).catch(() => {
    return undefined;
  });
  if (info === undefined || !info.isFile()) {
    throw new Error(
      `No note at ${note.relative}. Find it with ${TOOL_NAMES.notesSearch}, or create a new note with the write tool.`,
    );
  }
  const existing = await readFile(note.absolute, "utf8");
  const separator = existing === "" || existing.endsWith("\n") ? "" : "\n";
  await appendFile(note.absolute, `${separator}${addition}\n`);
  const count = addition.split("\n").length;
  return `Appended ${count} ${count === 1 ? "line" : "lines"} to ${note.relative}`;
}
