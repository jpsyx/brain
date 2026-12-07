import { constants } from "node:fs";
import { lstat, open, realpath } from "node:fs/promises";
import { extname, isAbsolute, relative, resolve, sep } from "node:path";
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

const NOTE_EXTENSIONS = [".md", ".txt"];
const TAIL_BYTES = 4096;

/** Whether a root-relative path stays inside the root, judged on whole segments. */
function isInside(relativePath: string): boolean {
  const normal = relativePath.split(sep).join("/");
  return normal !== "" && normal !== ".." && !normal.startsWith("../") && !isAbsolute(normal);
}

function hasHiddenSegment(relativePath: string): boolean {
  return relativePath.split(sep).join("/").split("/").some((segment) => {
    return segment.startsWith(".") && segment !== "." && !segment.startsWith("..");
  });
}

function describeOpenFailure(error: unknown, relativePath: string): Error {
  const code = (error as NodeJS.ErrnoException | undefined)?.code;
  switch (code) {
    case "ELOOP":
      return new Error(`${relativePath} is a symbolic link. ${TOOL_NAMES.noteAppend} only writes to real notes.`);
    case "EACCES":
    case "EPERM":
    case "EROFS":
      return new Error(`${relativePath} cannot be written: no permission to append to it.`);
    case "EISDIR":
    case "ENOENT":
    case "ENOTDIR":
      return new Error(
        `No note at ${relativePath}. Find it with ${TOOL_NAMES.notesSearch}, or create a new note with the write tool.`,
      );
    default:
      return new Error(`Could not append to ${relativePath}${code === undefined ? "" : ` (${code})`}. Try again.`);
  }
}

/**
 * Appends text to the end of an existing .md or .txt note inside the
 * workspace. It never creates a note: choosing where a new note belongs is
 * judgement, not a mechanical step. Symbolic links are resolved before the
 * workspace and protection checks, and the write goes through one handle
 * opened without following links.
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
  const outside = new Error(`${TOOL_NAMES.noteAppend} only writes inside the workspace.`);
  if (!isInside(note.relative)) {
    throw outside;
  }
  const protection = findProtection({ root: options.root, path: note.absolute });
  if (protection !== undefined) {
    throw new Error(protection);
  }
  const hidden = new Error(
    `${note.relative} is inside a hidden folder or is a hidden file. ${TOOL_NAMES.noteAppend} only edits ordinary notes.`,
  );
  if (hasHiddenSegment(note.relative)) {
    throw hidden;
  }
  if (!NOTE_EXTENSIONS.includes(extname(note.relative).toLowerCase())) {
    throw new Error(`Only .md and .txt notes can be appended to, not ${note.relative}.`);
  }
  const addition = options.text.replace(/[\r\n]+$/, "");
  if (addition.trim() === "") {
    throw new Error("Give the text to append.");
  }
  const missing = describeOpenFailure({ code: "ENOENT" }, note.relative);
  const [realRoot, realTarget] = await Promise.all([
    realpath(options.root),
    realpath(note.absolute).catch(() => {
      return undefined;
    }),
  ]);
  if (realTarget === undefined) {
    throw missing;
  }
  const realRelative = relative(realRoot, realTarget);
  if (!isInside(realRelative)) {
    throw outside;
  }
  if (hasHiddenSegment(realRelative)) {
    throw hidden;
  }
  const realProtection = findProtection({ root: realRoot, path: realTarget });
  if (realProtection !== undefined) {
    throw new Error(realProtection);
  }
  const link = await lstat(note.absolute).catch(() => {
    return undefined;
  });
  if (link?.isSymbolicLink() === true) {
    throw describeOpenFailure({ code: "ELOOP" }, note.relative);
  }
  let handle;
  try {
    handle = await open(realTarget, constants.O_RDWR | constants.O_APPEND | constants.O_NOFOLLOW);
  } catch (error) {
    throw describeOpenFailure(error, note.relative);
  }
  try {
    const info = await handle.stat();
    if (!info.isFile()) {
      throw missing;
    }
    let tail = "";
    if (info.size > 0) {
      const length = Math.min(info.size, TAIL_BYTES);
      const buffer = Buffer.alloc(length);
      await handle.read(buffer, 0, length, info.size - length);
      tail = buffer.toString("latin1");
    }
    const lastBreak = tail.lastIndexOf("\n");
    const eol = lastBreak > 0 && tail[lastBreak - 1] === "\r" ? "\r\n" : "\n";
    const separator = tail === "" || tail.endsWith("\n") ? "" : eol;
    const lines = addition.split(/\r?\n/);
    await handle.write(`${separator}${lines.join(eol)}${eol}`);
    const count = lines.length;
    return `Appended ${count} ${count === 1 ? "line" : "lines"} to ${note.relative}`;
  } catch (error) {
    throw error === missing ? error : describeOpenFailure(error, note.relative);
  } finally {
    await handle.close();
  }
}
