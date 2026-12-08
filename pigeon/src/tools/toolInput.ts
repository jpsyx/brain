import type { BrainRunner } from "../brain/runBrain/runBrain.ts";

/**
 * What every tool function takes: the runner bound to the workspace and the
 * tool's validated arguments.
 */
export type ToolInput<Params> = { run: BrainRunner; params: Params };
