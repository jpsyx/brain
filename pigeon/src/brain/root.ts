/**
 * The workspace root: the one brain launched Pigeon with, or the session's
 * directory when Pigeon was started by hand inside a workspace.
 *
 * @param options The environment and the session directory.
 * @returns The root directory.
 */
export function resolveWorkspaceRoot(options: {
  env: Readonly<Record<string, string | undefined>>;
  cwd: string;
}): string {
  const fromBrain = options.env["BRAIN_ROOT"];
  return fromBrain !== undefined && fromBrain !== "" ? fromBrain : options.cwd;
}
