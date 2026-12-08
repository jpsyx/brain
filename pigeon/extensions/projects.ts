import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRunnerFactory } from "../src/brain/root/root.ts";
import type { BrainRunner } from "../src/brain/runBrain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import { listProjects, listProjectsSchema } from "../src/tools/listProjects/listProjects.ts";
import { textResult } from "../src/tools/textResult.ts";

/** What the projects extension needs from the outside world. */
export type ProjectsDeps = { createRunner: (cwd: string) => BrainRunner };

/**
 * The project tool: counts and status, without reading project files.
 *
 * @param deps How to reach brain.
 * @returns The extension.
 */
export function createProjectsExtension(deps: ProjectsDeps) {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: TOOL_NAMES.projectsList,
      label: "List projects",
      description:
        "List the projects with status, priority, and due date. The first line counts them, including how many are open. Archived projects are not included.",
      parameters: listProjectsSchema,
      execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
        return textResult(await listProjects({ run: deps.createRunner(ctx.cwd), params }));
      },
    });
  };
}

/** The projects extension wired to the real brain binary and workspace root. */
export default createProjectsExtension({
  createRunner: defaultRunnerFactory,
});
