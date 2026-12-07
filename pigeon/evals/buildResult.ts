import type { RunMetrics } from "./metrics.ts";
import { isFalseSuccess } from "./report.ts";
import type { ScenarioResult } from "./report.ts";
import type { ProcessOutcome } from "./runOutcome.ts";

/**
 * Builds the saved record for one run. A run whose process crashed or timed
 * out is recorded as such: never a pass, never a false success, with its exit
 * status, signal, and stderr tail kept so the report can say why.
 *
 * @param options The scenario, its judged result, the parsed metrics, and how the process ended.
 * @returns The result.
 */
export function buildScenarioResult(options: {
  id: string;
  kind: "read" | "change";
  repeat: number;
  pass: boolean;
  seconds: number;
  metrics: RunMetrics;
  outcome: ProcessOutcome;
}): ScenarioResult {
  const { metrics, outcome } = options;
  const pass = options.pass && !outcome.crashed;
  return {
    id: options.id,
    kind: options.kind,
    repeat: options.repeat,
    pass,
    falseSuccess: !outcome.crashed && isFalseSuccess({ kind: options.kind, pass, answer: metrics.answer }),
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
    answer: metrics.answer.slice(0, 400),
    crashed: outcome.crashed,
    exitStatus: outcome.exitStatus,
    signal: outcome.signal,
    stderrTail: outcome.stderrTail,
  };
}
