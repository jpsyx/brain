import { constants } from "node:fs";
import { lstat, open, realpath } from "node:fs/promises";
import type { FileHandle } from "node:fs/promises";
import { extname, isAbsolute, relative, resolve, sep } from "node:path";
import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure } from "../../brain/runBrain/runBrain.ts";
import { parseSearchReport } from "../../brain/shapes/shapes.ts";
import { findProtection } from "../../guard/findProtection/findProtection.ts";
import { TOOL_NAMES } from "../names.ts";
import { isDefined } from "../../utils/isDefined.ts";
import type { ToolInput } from "../toolInput.ts";

const DEFAULT_SEARCH_LIMIT = 20;
const MAX_SEARCH_LIMIT = 50;
const NOTE_EXTENSIONS = [".md", ".txt"];
const TAIL_BYTES = 4096;

/** The parameters of the `search_notes` tool: the words and a result cap. */
export const searchNotesSchema = Type.Object({
  query: Type.String({
    description:
      'One to three distinctive words, for example "oil change". Every word must appear on the same line, or in the file name.',
  }),
  limit: Type.Optional(
    Type.Integer({ minimum: 1, maximum: MAX_SEARCH_LIMIT, description: "How many matches to return. Default 20." }),
  ),
});
/** The validated arguments of `search_notes`. */
export type SearchNotesParams = Static<typeof searchNotesSchema>;

/** The parameters of the `append_note` tool: a note's path and the text. */
export const appendNoteSchema = Type.Object({
  path: Type.String({ description: "The note's path inside the workspace, as search_notes printed it." }),
  text: Type.String({ description: "The line or lines to add at the end of the note." }),
});
/** The validated arguments of `append_note`. */
export type AppendNoteParams = Static<typeof appendNoteSchema>;

/**
 * Finds notes by content and by path. Backs the `search_notes` tool that the
 * notes extension registers.
 *
 * @param options The runner bound to the workspace, and the query.
 * @returns Matching lines with their paths.
 */
export async function searchNotes(options: ToolInput<SearchNotesParams>): Promise<string> {
  const { run, params } = options;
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
  return [
    ...report.hits.map((hit) => {
      return hit.line === null
        ? `${hit.path} (the file name matches)`
        : `${hit.path}:${hit.line}: ${hit.text ?? ""}`;
    }),
    report.truncated
      ? `(Showing ${report.hits.length} of ${report.total}. Add a word to narrow it.)`
      : undefined,
  ]
    .filter(isDefined)
    .join("\n");
}

/**
 * Where a note path points, as an absolute path and relative to the root.
 *
 * @param options The workspace root and the path the model gave.
 * @returns Both forms of the path.
 */
export function getNotePathsFromPath(options: { root: string; path: string }): {
  absolute: string;
  relative: string;
} {
  const absolute = resolve(options.root, options.path.trim().replace(/^@/, ""));
  return { absolute, relative: relative(options.root, absolute).split(sep).join("/") };
}

/**
 * Whether a root-relative path stays inside the root, judged on whole segments.
 */
function _isInside(relativePath: string): boolean {
  const normal = relativePath.split(sep).join("/");
  return normal !== "" && normal !== ".." && !normal.startsWith("../") && !isAbsolute(normal);
}

/**
 * Whether any segment of a root-relative path names a hidden file or folder.
 */
function _hasHiddenSegment(relativePath: string): boolean {
  return relativePath.split(sep).join("/").split("/").some((segment) => {
    return segment.startsWith(".") && segment !== "." && !segment.startsWith("..");
  });
}

/** Turns a failure to open a note into the message the model sees. */
function _describeOpenFailure(error: unknown, relativePath: string): Error {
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

type _CheckedNote = { relative: string; realTarget: string; missing: Error };

function _outsideError(): Error {
  return new Error(`${TOOL_NAMES.noteAppend} only writes inside the workspace.`);
}

function _hiddenError(relativePath: string): Error {
  return new Error(
    `${relativePath} is inside a hidden folder or is a hidden file. ${TOOL_NAMES.noteAppend} only edits ordinary notes.`,
  );
}

/** The checks that need only the path and the text, not the disk. */
function _checkNoteLexically(options: { root: string; path: string; text: string }): {
  relative: string;
  absolute: string;
} {
  const note = getNotePathsFromPath(options);
  if (!_isInside(note.relative)) {
    throw _outsideError();
  }
  const protection = findProtection({ root: options.root, path: note.absolute });
  if (protection !== undefined) {
    throw new Error(protection);
  }
  if (_hasHiddenSegment(note.relative)) {
    throw _hiddenError(note.relative);
  }
  if (!NOTE_EXTENSIONS.includes(extname(note.relative).toLowerCase())) {
    throw new Error(`Only .md and .txt notes can be appended to, not ${note.relative}.`);
  }
  if (options.text.replace(/[\r\n]+$/, "").trim() === "") {
    throw new Error("Give the text to append.");
  }
  return note;
}

/** The checks on where the path really lands, after symbolic links. */
async function _checkNoteOnDisk(options: {
  root: string;
  note: { relative: string; absolute: string };
  missing: Error;
}): Promise<string> {
  const { root, note, missing } = options;
  const [realRoot, realTarget] = await Promise.all([
    realpath(root),
    realpath(note.absolute).catch(() => {
      return undefined;
    }),
  ]);
  if (realTarget === undefined) {
    throw missing;
  }
  const realRelative = relative(realRoot, realTarget);
  if (!_isInside(realRelative)) {
    throw _outsideError();
  }
  if (_hasHiddenSegment(realRelative)) {
    throw _hiddenError(note.relative);
  }
  const realProtection = findProtection({ root: realRoot, path: realTarget });
  if (realProtection !== undefined) {
    throw new Error(realProtection);
  }
  const link = await lstat(note.absolute).catch(() => {
    return undefined;
  });
  if (link?.isSymbolicLink() === true) {
    throw _describeOpenFailure({ code: "ELOOP" }, note.relative);
  }
  return realTarget;
}

/**
 * Runs every check that must pass before a note may be written, and returns
 * the real path to open. Symbolic links are resolved before the workspace and
 * protection checks.
 */
async function _checkNote(options: { root: string; path: string; text: string }): Promise<_CheckedNote> {
  const note = _checkNoteLexically(options);
  const missing = _describeOpenFailure({ code: "ENOENT" }, note.relative);
  const realTarget = await _checkNoteOnDisk({ root: options.root, note, missing });
  return { relative: note.relative, realTarget, missing };
}

/** The last few bytes of a note, to see how its last line ends. */
async function _readTail(handle: FileHandle, size: number): Promise<string> {
  if (size === 0) {
    return "";
  }
  const length = Math.min(size, TAIL_BYTES);
  const buffer = Buffer.alloc(length);
  await handle.read(buffer, 0, length, size - length);
  return buffer.toString("latin1");
}

/** The line ending a note already uses, judged from its tail. */
function _lineEnding(tail: string): string {
  const lastBreak = tail.lastIndexOf("\n");
  return lastBreak > 0 && tail[lastBreak - 1] === "\r" ? "\r\n" : "\n";
}

/**
 * Appends text to the end of an existing .md or .txt note inside the
 * workspace. It never creates a note: choosing where a new note belongs is
 * judgement, not a mechanical step.
 *
 * @param options The workspace root, the note, and the text.
 * @returns What was appended.
 */
export async function appendNote(options: {
  root: string;
  path: string;
  text: string;
}): Promise<string> {
  const note = await _checkNote(options);
  const addition = options.text.replace(/[\r\n]+$/, "");
  let handle;
  try {
    // One handle opened without following links, so the checked path is the
    // path written.
    handle = await open(note.realTarget, constants.O_RDWR | constants.O_APPEND | constants.O_NOFOLLOW);
  } catch (error) {
    throw _describeOpenFailure(error, note.relative);
  }
  try {
    const info = await handle.stat();
    if (!info.isFile()) {
      throw note.missing;
    }
    const tail = await _readTail(handle, info.size);
    const eol = _lineEnding(tail);
    const separator = tail === "" || tail.endsWith("\n") ? "" : eol;
    const lines = addition.split(/\r?\n/);
    await handle.write(`${separator}${lines.join(eol)}${eol}`);
    const numLines = lines.length;
    return `Appended ${numLines} ${numLines === 1 ? "line" : "lines"} to ${note.relative}`;
  } catch (error) {
    throw error === note.missing ? error : _describeOpenFailure(error, note.relative);
  } finally {
    await handle.close();
  }
}
