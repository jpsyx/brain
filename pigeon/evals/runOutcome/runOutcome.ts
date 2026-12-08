import type { ProcessResult } from "../process/process.ts";

/** How a child process ended, apart from what the model answered. */
export type ProcessOutcome = {
  /**
   * The process failed, was killed, timed out, or never started. A crash is not
   * a wrong answer.
   */
  crashed: boolean;
  exitStatus?: number;
  signal?: string;
  /** The end of stderr, bounded. */
  stderrTail: string;
  /**
   * One short phrase for the report line. Empty when the process ended cleanly.
   */
  description: string;
};

const STDERR_TAIL_CHARS = 600;

/**
 * The last part of a stream, trimmed.
 *
 * @param options The whole stream and the most characters to keep (a
 *   default applies).
 * @returns The tail.
 */
export function stderrTail(options: { text: string; limit?: number }): string {
  const { text, limit = STDERR_TAIL_CHARS } = options;
  return text.trim().slice(-limit).trim();
}

function _describeEnd(options: {
  error: string | undefined;
  signal: string | undefined;
  status: number | undefined;
}): string {
  const { error, signal, status } = options;
  if (error !== undefined) {
    return error;
  }
  if (signal !== undefined) {
    return `killed by ${signal}`;
  }
  return status !== 0 ? `exit ${status}` : "";
}

/**
 * Tells a crashed, killed, or timed-out run from one that simply ended.
 *
 * @param options Exit status, signal, stderr, and a spawn or timeout error.
 * @returns The outcome.
 */
export function classifyProcess(
  options: Pick<ProcessResult, "status" | "signal" | "stderr" | "error">,
): ProcessOutcome {
  const { status, signal, error } = options;
  const crashed = error !== undefined || signal !== undefined || status !== 0;
  return {
    crashed,
    ...(status === undefined ? {} : { exitStatus: status }),
    ...(signal === undefined ? {} : { signal }),
    stderrTail: stderrTail({ text: options.stderr }),
    description: _describeEnd({ error, signal, status }),
  };
}
