import { execFile } from "node:child_process";

/** What one `brain` invocation produced. */
export type BrainResult = { stdout: string; stderr: string; code: number };

/** Runs `brain` with the given arguments. Resolves even when brain fails. */
export type BrainRunner = (args: readonly string[]) => Promise<BrainResult>;

/** More output than this means the arguments were wrong, not that there is data. */
const MAX_OUTPUT_BYTES = 8 * 1024 * 1024;

/**
 * Builds a runner bound to one directory, normally the workspace root, so
 * brain selects that workspace.
 *
 * @param options The directory to run in, and the command when it is not `brain` on the PATH.
 * @returns The runner.
 */
export function createBrainRunner(options: {
  cwd: string;
  command?: string;
}): BrainRunner {
  const { cwd, command = "brain" } = options;
  return (args) => {
    return new Promise((resolve) => {
      execFile(
        command,
        [...args],
        {
          cwd,
          env: { ...process.env, NO_COLOR: "1" },
          maxBuffer: MAX_OUTPUT_BYTES,
        },
        (error, stdout, stderr) => {
          const code =
            error === null ? 0 : typeof error.code === "number" ? error.code : 1;
          const errorText =
            stderr.trim() === "" && error !== null ? error.message : stderr.trim();
          resolve({ stdout: stdout.trim(), stderr: errorText, code });
        },
      );
    });
  };
}

/**
 * The text to hand the model when brain failed: what brain said, or its exit code.
 *
 * @param result A failed result.
 * @returns One message.
 */
export function describeFailure(result: Readonly<BrainResult>): string {
  if (result.stderr !== "") {
    return result.stderr;
  }
  return result.stdout !== "" ? result.stdout : `brain exited with code ${result.code}`;
}
