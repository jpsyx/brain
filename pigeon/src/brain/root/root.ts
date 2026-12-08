import { execFileSync } from "node:child_process";
import { isAbsolute } from "node:path";
import { createBrainRunner } from "../runBrain/runBrain.ts";
import type { BrainRunner } from "../runBrain/runBrain.ts";

/** Finds the workspace root that contains a directory, or says it cannot. */
export type AskBrain = (options: { cwd: string }) => string | undefined;

/**
 * Asks the real `brain` which workspace contains a directory, the same way
 * every brain command run there decides, by running `brain env get root`.
 *
 * @param options The directory to ask from, and another command, for tests.
 * @returns The absolute root, or undefined when brain failed or printed
 *   anything else.
 */
export function askBrainForRoot(options: {
  cwd: string;
  command?: string;
  args?: readonly string[];
}): string | undefined {
  const { cwd } = options;
  try {
    const out = execFileSync(options.command ?? "brain", [...(options.args ?? ["env", "get", "root"])], {
      cwd,
      env: { ...process.env, NO_COLOR: "1" },
      stdio: ["ignore", "pipe", "ignore"],
      timeout: 10_000,
      encoding: "utf8",
    }).trim();
    return out !== "" && isAbsolute(out) ? out : undefined;
  } catch {
    return undefined;
  }
}

/**
 * The workspace root: the one brain launched Pigeon with, else the one brain
 * says contains the session directory (Pigeon may be started in a subfolder
 * such as `areas/`), else the session directory itself.
 *
 * @param options The environment, the session directory, and how to ask brain.
 * @returns The root directory.
 */
export function getWorkspaceRootFromEnv(options: {
  env: Readonly<Record<string, string | undefined>>;
  cwd: string;
  askBrain?: AskBrain;
}): string {
  const fromBrain = options.env["BRAIN_ROOT"];
  if (fromBrain !== undefined && fromBrain !== "") {
    return fromBrain;
  }
  return options.askBrain?.({ cwd: options.cwd }) ?? options.cwd;
}

/**
 * A resolver that asks brain once per directory, so the tools, the guard and
 * `append_note` all use one root for a session.
 *
 * @param options The environment and how to ask brain.
 * @returns A function from session directory to root.
 */
export function createRootResolver(options: {
  env: Readonly<Record<string, string | undefined>>;
  askBrain: AskBrain;
}): (cwd: string) => string {
  const cache = new Map<string, string>();
  return (cwd) => {
    const known = cache.get(cwd);
    if (known !== undefined) {
      return known;
    }
    const root = getWorkspaceRootFromEnv({ ...options, cwd });
    cache.set(cwd, root);
    return root;
  };
}

/**
 * The resolver every extension uses: the real environment and the real brain.
 */
export const defaultRootResolver: (cwd: string) => string = createRootResolver({
  env: process.env,
  askBrain: askBrainForRoot,
});

/**
 * Makes runners that always run brain at the workspace root, whatever
 * directory the session started in.
 *
 * @param options How to find the root and how to build a runner there.
 * @returns A function from session directory to runner.
 */
export function rootedRunnerFactory(options: {
  getRootFromCwd: (cwd: string) => string;
  create: (root: string) => BrainRunner;
}): (cwd: string) => BrainRunner {
  return (cwd) => {
    return options.create(options.getRootFromCwd(cwd));
  };
}

/**
 * The runner factory every extension entry point uses: brain runs at the
 * workspace root found by the default root resolver.
 */
export const defaultRunnerFactory: (cwd: string) => BrainRunner = rootedRunnerFactory({
  getRootFromCwd: defaultRootResolver,
  create: (root) => {
    return createBrainRunner({ cwd: root });
  },
});
