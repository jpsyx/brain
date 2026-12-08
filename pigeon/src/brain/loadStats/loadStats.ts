import type { BrainRunner } from "../runBrain/runBrain.ts";
import { parseStats } from "../shapes/shapes.ts";
import type { StatsReport } from "../shapes/shapes.ts";

/**
 * Asks brain for the workspace snapshot. Undefined means brain could not
 * report it: facts are an optimization, so callers carry on without them.
 *
 * @param run The runner bound to the workspace.
 * @returns The stats, or undefined.
 */
export async function loadStats(run: BrainRunner): Promise<StatsReport | undefined> {
  const result = await run(["stats", "--json"]);
  return result.code === 0 ? parseStats(result.stdout) : undefined;
}
