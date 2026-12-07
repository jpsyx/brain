import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRootResolver, rootedRunnerFactory } from "../src/brain/root.ts";
import { createBrainRunner } from "../src/brain/runBrain.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import { listProjects, listProjectsSchema } from "../src/tools/projects.ts";
import { textResult } from "../src/tools/result.ts";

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
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await listProjects(deps.createRunner(ctx.cwd), params));
      },
    });
  };
}

export default createProjectsExtension({
  createRunner: rootedRunnerFactory({
    resolveRoot: defaultRootResolver,
    create: (root) => {
      return createBrainRunner({ cwd: root });
    },
  }),
});
