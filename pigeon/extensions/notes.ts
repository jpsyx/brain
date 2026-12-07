import { withFileMutationQueue } from "@earendil-works/pi-coding-agent";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRootResolver, rootedRunnerFactory } from "../src/brain/root.ts";
import { createBrainRunner } from "../src/brain/runBrain.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import {
  appendNote,
  appendNoteSchema,
  resolveNote,
  searchNotes,
  searchNotesSchema,
} from "../src/tools/notes.ts";
import { textResult } from "../src/tools/result.ts";

/** What the notes extension needs from the outside world. */
export type NotesDeps = {
  createRunner: (cwd: string) => BrainRunner;
  resolveRoot: (cwd: string) => string;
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
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await searchNotes(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.noteAppend,
      label: "Append to a note",
      description:
        "Add a line or lines to the end of a note that already exists, for example a new row in a log. For any other change to a note, use the edit tool.",
      parameters: appendNoteSchema,
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        const root = deps.resolveRoot(ctx.cwd);
        const { absolute } = resolveNote({ root, path: params.path });
        return textResult(
          await withFileMutationQueue(absolute, () => {
            return appendNote({ root, path: params.path, text: params.text });
          }),
        );
      },
    });
  };
}

export default createNotesExtension({
  createRunner: rootedRunnerFactory({
    resolveRoot: defaultRootResolver,
    create: (root) => {
      return createBrainRunner({ cwd: root });
    },
  }),
  resolveRoot: defaultRootResolver,
});
