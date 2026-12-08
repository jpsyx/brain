import { spawn } from "node:child_process";
import type { ChildProcessByStdio } from "node:child_process";
import type { Readable } from "node:stream";

/** What a finished child left behind. */
export type ProcessResult = {
  status?: number;
  signal?: string;
  stdout: string;
  stderr: string;
  /**
   * Set when the process could not start or was stopped for running too long.
   */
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

/** What `runProcess` runs and how long it may take. */
export type ProcessOptions = {
  command: string;
  args: readonly string[];
  cwd: string;
  env: NodeJS.ProcessEnv;
  timeoutMs: number;
};

type _Output = { stdout: string; stderr: string };

function _collectOutput(child: ChildProcessByStdio<null, Readable, Readable>): _Output {
  const output: _Output = { stdout: "", stderr: "" };
  child.stdout.setEncoding("utf8");
  child.stderr.setEncoding("utf8");
  child.stdout.on("data", (chunk: string) => {
    if (output.stdout.length < MAX_OUTPUT_CHARS) {
      output.stdout += chunk;
    }
  });
  child.stderr.on("data", (chunk: string) => {
    output.stderr = (output.stderr + chunk).slice(-64 * 1024);
  });
  return output;
}

/**
 * Runs a command with stdin closed, in its own process group so a timeout
 * (or the parent being interrupted) stops its children too.
 *
 * @param options The command, its arguments, the working directory, the
 *   environment, and the time limit.
 * @returns How it ended. Never rejects.
 */
export function runProcess(options: ProcessOptions): Promise<ProcessResult> {
  return new Promise((resolve) => {
    let error: string | undefined;
    let settled = false;
    const child = spawn(options.command, [...options.args], {
      cwd: options.cwd,
      env: options.env,
      stdio: ["ignore", "pipe", "pipe"],
      detached: true,
    });
    const output = _collectOutput(child);
    const pid = child.pid;
    if (pid !== undefined) {
      _live.add(pid);
    }
    const finish = (status?: number, signal?: string): void => {
      if (settled) {
        return;
      }
      settled = true;
      clearTimeout(timer);
      if (pid !== undefined) {
        _killGroup(pid);
        _live.delete(pid);
      }
      resolve({
        ...(status === undefined ? {} : { status }),
        ...(signal === undefined ? {} : { signal }),
        ...output,
        ...(error === undefined ? {} : { error }),
      });
    };
    const timer = setTimeout(() => {
      error = `timed out after ${Math.round(options.timeoutMs / 1000)}s`;
      if (pid !== undefined) {
        _killGroup(pid);
      }
    }, options.timeoutMs);
    child.on("error", (spawnError) => {
      error = spawnError.message;
      finish();
    });
    child.on("close", (status, signal) => {
      finish(status ?? undefined, signal ?? undefined);
    });
  });
}
