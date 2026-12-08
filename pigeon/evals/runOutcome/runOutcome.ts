/** How a child process ended, apart from what the model answered. */
export type ProcessOutcome = {
  /** The process failed, was killed, timed out, or never started. A crash is not a wrong answer. */
  crashed: boolean;
  exitStatus: number | null;
  signal: string | null;
  /** The end of stderr, bounded. */
  stderrTail: string;
  /** One short phrase for the report line. Empty when the process ended cleanly. */
  description: string;
};

const STDERR_TAIL_CHARS = 600;

/**
 * The last part of a stream, trimmed.
 *
 * @param text The whole stream.
 * @param limit The most characters to keep.
 * @returns The tail.
 */
export function stderrTail(text: string, limit: number = STDERR_TAIL_CHARS): string {
  return text.trim().slice(-limit).trim();
}

/**
 * Tells a crashed, killed, or timed-out run from one that simply ended.
 *
 * @param options Exit status, signal, stderr, and a spawn or timeout error.
 * @returns The outcome.
 */
export function classifyProcess(options: {
  status: number | null;
  signal: string | null;
  stderr: string;
  error?: string | undefined;
}): ProcessOutcome {
  const { status, signal, error } = options;
  const crashed = error !== undefined || signal !== null || status !== 0;
  let description = "";
  if (error !== undefined) {
    description = error;
  } else if (signal !== null) {
    description = `killed by ${signal}`;
  } else if (status !== 0) {
    description = `exit ${status}`;
  }
  return {
    crashed,
    exitStatus: status,
    signal,
    stderrTail: stderrTail(options.stderr),
    description,
  };
}
