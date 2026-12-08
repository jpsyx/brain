import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRunnerFactory } from "../src/brain/root/root.ts";
import type { BrainRunner } from "../src/brain/runBrain/runBrain.ts";
import { loadStats } from "../src/brain/loadStats/loadStats.ts";
import { makeFactsMessageFromStats, makeWorkspaceSectionFromStats } from "../src/prompt/facts/facts.ts";

/** What the context extension needs from the outside world. */
export type ContextDeps = {
  createRunner: (cwd: string) => BrainRunner;
  now: () => Date;
};

/**
 * Tells the model what code already knows, before every request, so it never
 * spends a model call finding out.
 *
 * Facts that rarely change go in the system prompt. Facts that change often
 * go in a hidden message at the end of the conversation, which leaves the
 * cached prompt above it valid.
 *
 * @param deps How to reach brain and the clock.
 * @returns The extension.
 */
export function createContextExtension(deps: ContextDeps) {
  return (pi: ExtensionAPI): void => {
    pi.on("before_agent_start", async (event, ctx) => {
      const stats = await loadStats(deps.createRunner(ctx.cwd));
      event.systemPromptOptions.sections["workspace"] = makeWorkspaceSectionFromStats(stats);
      if (event.messageType !== "user") {
        return undefined;
      }
      return {
        message: {
          customType: "pigeon-facts",
          content: makeFactsMessageFromStats({ now: deps.now(), stats }),
          display: false,
        },
      };
    });
  };
}

/** The context extension wired to the real brain binary and workspace root. */
export default createContextExtension({
  createRunner: defaultRunnerFactory,
  now: () => {
    return new Date();
  },
});
