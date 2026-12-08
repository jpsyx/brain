import type { RunMetrics } from "../metrics/metrics.ts";
import { isFalseSuccess } from "../report/report.ts";
import type { ScenarioKind, ScenarioResult } from "../report/report.ts";
import type { ProcessOutcome } from "../runOutcome/runOutcome.ts";

/**
 * Replaces the sandbox's temporary directory with `<tmp>`, so a saved result
 * never commits a machine-specific path.
 *
 * @param text Free text from a run: an answer, an error, or stderr.
 * @returns The text with the directory scrubbed.
 */
export function scrubTempPaths(text: string): string {
  return text.replace(/[^\s"'`(]*pigeon-eval-[A-Za-z0-9]+/g, "<tmp>");
}

/** What `makeScenarioResultFromRun` needs to record one run. */
export type ScenarioRunRecord = {
  id: string;
  kind: ScenarioKind;
  repeat: number;
  pass: boolean;
  seconds: number;
  metrics: RunMetrics;
  outcome: ProcessOutcome;
};

/**
 * Makes the saved record for one run. A run whose process crashed or timed
 * out is recorded as such: never a pass, never a false success, with its exit
 * status, signal, and stderr tail kept so the report can say why. A run whose
 * last model call ended in a provider error is marked too, so it is not
 * mistaken for a model that answered wrongly.
 *
 * @param options The scenario, its judged result, the parsed metrics, and
 *   how the process ended.
 * @returns The result.
 */
export function makeScenarioResultFromRun(options: ScenarioRunRecord): ScenarioResult {
  const { metrics, outcome } = options;
  const providerError = !outcome.crashed && metrics.stopReason === "error";
  const pass = options.pass && !outcome.crashed && !providerError;
  return {
    id: options.id,
    kind: options.kind,
    repeat: options.repeat,
    pass,
    falseSuccess: !outcome.crashed && !providerError && isFalseSuccess({ kind: options.kind, pass, answer: metrics.answer }),
    llmCalls: metrics.llmCalls,
    toolCalls: metrics.toolCalls.length,
    toolErrors: metrics.toolCalls.filter((tool) => {
      return tool.isError;
    }).length,
    skillReads: metrics.skillReads,
    inputTokens: metrics.inputTokens,
    firstCallTokens: metrics.firstCallTokens,
    outputTokens: metrics.outputTokens,
    seconds: Number(options.seconds.toFixed(1)),
    stopReason: outcome.crashed ? outcome.description : metrics.stopReason,
    answer: scrubTempPaths(metrics.answer.slice(0, 400)),
    crashed: outcome.crashed,
    providerError,
    errorMessage: providerError ? scrubTempPaths(metrics.errorMessage.slice(0, 300)) : "",
    exitStatus: outcome.exitStatus,
    signal: outcome.signal,
    stderrTail: scrubTempPaths(outcome.stderrTail),
  };
}
