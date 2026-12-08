import { withFileMutationQueue } from "@earendil-works/pi-coding-agent";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRunnerFactory, defaultRootResolver } from "../src/brain/root/root.ts";
import type { BrainRunner } from "../src/brain/runBrain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import {
  appendNote,
  appendNoteSchema,
  getNotePathsFromPath,
  searchNotes,
  searchNotesSchema,
} from "../src/tools/notes/notes.ts";
import { textResult } from "../src/tools/textResult.ts";

/** What the notes extension needs from the outside world. */
export type NotesDeps = {
  createRunner: (cwd: string) => BrainRunner;
  getRootFromCwd: (cwd: string) => string;
};

/**
 * The note tools: find a fact, and add a line to a note that exists.
 *
 * @param deps How to reach brain and find the workspace root.
 * @returns The extension.
 */
export function createNotesExtension(deps: NotesDeps) {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: TOOL_NAMES.notesSearch,
      label: "Search notes",
      description:
        "Search every note in the brain by content and file name. Returns matching lines with their path and line number. Try a second, broader query when the first finds nothing.",
      parameters: searchNotesSchema,
      execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
        return textResult(await searchNotes({ run: deps.createRunner(ctx.cwd), params }));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.noteAppend,
      label: "Append to a note",
      description:
        "Add a line or lines to the end of a note that already exists, for example a new row in a log. For any other change to a note, use the edit tool.",
      parameters: appendNoteSchema,
      execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
        const root = deps.getRootFromCwd(ctx.cwd);
        const { absolute } = getNotePathsFromPath({ root, path: params.path });
        return textResult(
          await withFileMutationQueue(absolute, () => {
            return appendNote({ root, path: params.path, text: params.text });
          }),
        );
      },
    });
  };
}

/** The notes extension wired to the real brain binary and workspace root. */
export default createNotesExtension({
  createRunner: defaultRunnerFactory,
  getRootFromCwd: defaultRootResolver,
});
