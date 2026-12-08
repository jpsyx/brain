import { execFile, type ExecFileException } from "node:child_process";

/** What one `brain` invocation produced. */
export type BrainResult = { stdout: string; stderr: string; code: number };

/** Runs `brain` with the given arguments. Resolves even when brain fails. */
export type BrainRunner = (args: readonly string[]) => Promise<BrainResult>;

/**
 * More output than this means the arguments were wrong, not that there is data.
 */
const MAX_OUTPUT_BYTES = 8 * 1024 * 1024;

/**
 * brain's reminder that the local user has no persona; it prints one before
 * every command.
 */
const PERSONA_REMINDER = /\bhas no persona yet\b/;

/**
 * A brain command that has not finished by now is waiting on something it will
 * never get.
 */
const DEFAULT_TIMEOUT_MS = 30_000;

/** Where and how `createBrainRunner` runs brain. */
export type BrainRunnerOptions = {
  cwd: string;
  command?: string;
  timeoutMs?: number;
  maxOutputBytes?: number;
};

/**
 * Builds a runner bound to one directory, normally the workspace root, so
 * brain selects that workspace. Each run gets a closed stdin and is killed
 * after `timeoutMs`, so a command that prompts or opens a TUI cannot hang it.
 *
 * @param options The directory to run in, the command when it is not `brain` on
 *   the PATH, and the limits.
 * @returns The runner.
 */
export function createBrainRunner(options: BrainRunnerOptions): BrainRunner {
  const {
    cwd,
    command = "brain",
    timeoutMs = DEFAULT_TIMEOUT_MS,
    maxOutputBytes = MAX_OUTPUT_BYTES,
  } = options;
  return (args) => {
    return new Promise((resolve) => {
      const child = execFile(
        command,
        [...args],
        {
          cwd,
          env: { ...process.env, NO_COLOR: "1" },
          maxBuffer: maxOutputBytes,
          timeout: timeoutMs,
          killSignal: "SIGKILL",
        },
        (error, stdout, stderr) => {
          const errorText = stderr.trimEnd();
          if (error === null) {
            resolve({ stdout: stdout.trim(), stderr: errorText, code: 0 });
            return;
          }
          const code = typeof error.code === "number" ? error.code : 1;
          resolve({
            stdout: stdout.trim(),
            stderr: errorText === "" ? _explain(error, timeoutMs, maxOutputBytes) : errorText,
            code,
          });
        },
      );
      child.stdin?.end();
    });
  };
}

/** Says why a run failed when brain itself said nothing. */
function _explain(
  error: Readonly<ExecFileException>,
  timeoutMs: number,
  maxOutputBytes: number,
): string {
  if (error.code === "ERR_CHILD_PROCESS_STDIO_MAXBUFFER") {
    return `brain printed more than ${maxOutputBytes} bytes`;
  }
  if (error.killed === true && error.signal === "SIGKILL") {
    return `brain timed out after ${timeoutMs}ms`;
  }
  if (typeof error.signal === "string") {
    return `brain was killed by ${error.signal}`;
  }
  if (typeof error.code === "number") {
    return `brain exited with code ${error.code}`;
  }
  return error.message;
}

function _cleanLines(text: string): string {
  return text
    .split("\n")
    .filter((line) => {
      return line.trim() !== "" && !PERSONA_REMINDER.test(line);
    })
    .join("\n")
    .trim();
}

/**
 * brain's own report of what a command did. Listings go to stdout, but the
 * mutation commands (`defer`, `complete`) print their report to stderr, so
 * this takes stdout when it has text and stderr otherwise, without the
 * persona reminder.
 *
 * @param result A finished run.
 * @returns The report, or an empty string when brain printed nothing.
 */
export function reportText(result: Readonly<BrainResult>): string {
  const stdoutText = result.stdout.trim();
  return stdoutText !== "" ? stdoutText : _cleanLines(result.stderr);
}

/**
 * The text to hand the model when brain failed: what brain said, or its exit
 * code.
 *
 * @param result A failed result.
 * @returns One message.
 */
export function describeFailure(result: Readonly<BrainResult>): string {
  const stderrText = _cleanLines(result.stderr);
  if (stderrText !== "") {
    return stderrText;
  }
  return result.stdout !== "" ? result.stdout : `brain exited with code ${result.code}`;
}
