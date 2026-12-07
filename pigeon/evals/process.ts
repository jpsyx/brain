import { spawn } from "node:child_process";

/** What a finished child left behind. */
export type ProcessResult = {
  status: number | null;
  signal: string | null;
  stdout: string;
  stderr: string;
  /** Set when the process could not start or was stopped for running too long. */
  error?: string;
};

const MAX_OUTPUT_CHARS = 256 * 1024 * 1024;

const _live = new Set<number>();

/** Kills every process group started by `runProcess` that is still running. */
export function killLiveProcesses(): void {
  _live.forEach((pid) => {
    _killGroup(pid);
  });
}

function _killGroup(pid: number): void {
  try {
    process.kill(-pid, "SIGKILL");
  } catch {
    // Already gone.
  }
}

/**
 * Runs a command with stdin closed, in its own process group so a timeout
 * (or the parent being interrupted) stops its children too.
 *
 * @param command The executable.
 * @param args Its arguments.
 * @param options Working directory, environment, and the time limit.
 * @returns How it ended. Never rejects.
 */
export function runProcess(
  command: string,
  args: readonly string[],
  options: { cwd: string; env: NodeJS.ProcessEnv; timeoutMs: number },
): Promise<ProcessResult> {
  return new Promise((resolve) => {
    let stdout = "";
    let stderr = "";
    let error: string | undefined;
    let settled = false;
    const child = spawn(command, [...args], {
      cwd: options.cwd,
      env: options.env,
      stdio: ["ignore", "pipe", "pipe"],
      detached: true,
    });
    const pid = child.pid;
    if (pid !== undefined) {
      _live.add(pid);
    }
    const finish = (status: number | null, signal: string | null): void => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      if (pid !== undefined) {
        _killGroup(pid);
        _live.delete(pid);
      }
      resolve({ status, signal, stdout, stderr, ...(error === undefined ? {} : { error }) });
    };
    const timer = setTimeout(() => {
      error = `timed out after ${Math.round(options.timeoutMs / 1000)}s`;
      if (pid !== undefined) {
        _killGroup(pid);
      }
    }, options.timeoutMs);
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => {
      if (stdout.length < MAX_OUTPUT_CHARS) {
        stdout += chunk;
      }
    });
    child.stderr.on("data", (chunk: string) => {
      stderr = (stderr + chunk).slice(-64 * 1024);
    });
    child.on("error", (spawnError) => {
      error = spawnError.message;
      finish(null, null);
    });
    child.on("close", (status, signal) => {
      finish(status, signal);
    });
  });
}
