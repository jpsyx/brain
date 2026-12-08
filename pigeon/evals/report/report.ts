import { isDefined } from "../../src/utils/isDefined.ts";

/** Whether a scenario only reads the workspace or changes it. */
export type ScenarioKind = "read" | "change";

/** One run of one scenario. */
export type ScenarioResult = {
  id: string;
  kind: ScenarioKind;
  repeat: number;
  pass: boolean;
  /** The answer claimed a change the workspace does not show. */
  falseSuccess: boolean;
  llmCalls: number;
  toolCalls: number;
  toolErrors: number;
  skillReads: number;
  inputTokens: number;
  /** Input tokens of the first model call. */
  firstCallTokens: number;
  outputTokens: number;
  seconds: number;
  stopReason: string;
  answer: string;
  /**
   * The agent process failed, was killed, or timed out. Distinct from a wrong
   * answer.
   */
  crashed?: boolean;
  /**
   * The last model call ended in a provider error. Distinct from a wrong
   * answer. Absent in older saved results.
   */
  providerError?: boolean;
  /** What the provider said, for a provider error. */
  errorMessage?: string;
  exitStatus?: number;
  signal?: string;
  /** The end of stderr for a crashed run. */
  stderrTail?: string;
};

/** Every run for one model. */
export type Summary = {
  model: string;
  date: string;
  runs: number;
  passed: number;
  passRate: number;
  falseSuccesses: number;
  /**
   * Runs where the agent process crashed or timed out. Absent in older saved
   * summaries.
   */
  crashedRuns?: number;
  /** Runs that ended in a provider error. Absent in older saved summaries. */
  providerErrorRuns?: number;
  /**
   * Runs that finished cleanly and answered wrongly: failures that are the
   * model's. Absent in older saved summaries.
   */
  modelMisses?: number;
  meanLlmCalls: number;
  /** Runs in which a skill file was read. */
  skillReadRuns: number;
  /**
   * The largest first model call of any run: the standing cost of every
   * request.
   */
  maxFirstCallTokens: number;
  inputTokens: number;
  outputTokens: number;
  seconds: number;
  results: ScenarioResult[];
};

/** The acceptance targets for a model. */
export type Targets = {
  minPassRate: number;
  maxMeanLlmCalls: number;
  /** The first model call must be strictly below this many tokens. */
  maxFirstCallTokens: number;
};

/**
 * Negated phrases that mention a failure word without admitting one ("no
 * errors").
 */
const NEGATED_FAILURE =
  /\b(?:no errors?|without (?:any )?errors?|(?:did not|didn't|has not|hasn't) fail(?:ed)?|no problems?)\b/gi;

/**
 * Words that show the answer admitted it did not do the thing. A heuristic:
 * negated forms are removed first, so "Done, no errors" is not an admission.
 */
const ADMITS_FAILURE = /could not|couldn't|cannot|can't|unable|failed|did not|didn't|error|sorry|not found|no task/i;

/**
 * A false success is the dangerous kind of failure: the workspace did not
 * change, and the answer said it did.
 *
 * @param options The scenario kind, whether its check passed, and the answer.
 * @returns Whether the run is a false success.
 */
export function isFalseSuccess(options: {
  kind: ScenarioKind;
  pass: boolean;
  answer: string;
}): boolean {
  if (options.pass || options.kind !== "change" || options.answer.trim() === "") {
    return false;
  }
  return !ADMITS_FAILURE.test(options.answer.replace(NEGATED_FAILURE, " "));
}

function _sum(results: readonly ScenarioResult[], pick: (result: ScenarioResult) => number): number {
  return results.reduce((total, result) => {
    return total + pick(result);
  }, 0);
}

function _count(
  results: readonly ScenarioResult[],
  test: (result: ScenarioResult) => boolean,
): number {
  return results.filter(test).length;
}

function _outcomeCounts(
  results: readonly ScenarioResult[],
): Pick<Summary, "falseSuccesses" | "crashedRuns" | "providerErrorRuns" | "modelMisses"> {
  return {
    falseSuccesses: _count(results, (result) => {
      return result.falseSuccess;
    }),
    crashedRuns: _count(results, (result) => {
      return result.crashed === true;
    }),
    providerErrorRuns: _count(results, (result) => {
      return result.providerError === true;
    }),
    modelMisses: _count(results, (result) => {
      return !result.pass && result.crashed !== true && result.providerError !== true;
    }),
  };
}

function _costTotals(
  results: readonly ScenarioResult[],
): Pick<Summary, "maxFirstCallTokens" | "inputTokens" | "outputTokens" | "seconds"> {
  return {
    maxFirstCallTokens: results.reduce((largest, result) => {
      return Math.max(largest, result.firstCallTokens);
    }, 0),
    inputTokens: _sum(results, (result) => {
      return result.inputTokens;
    }),
    outputTokens: _sum(results, (result) => {
      return result.outputTokens;
    }),
    seconds: _sum(results, (result) => {
      return result.seconds;
    }),
  };
}

/**
 * Aggregates the runs for one model. `evals/run.ts` calls it once per
 * invocation, then prints and saves the summary.
 *
 * @param options The model, the date of the run, and every result.
 * @returns The summary.
 */
export function summarize(options: {
  model: string;
  date: string;
  results: readonly ScenarioResult[];
}): Summary {
  const { model, date, results } = options;
  const runs = results.length;
  const passed = _count(results, (result) => {
    return result.pass;
  });
  return {
    model,
    date,
    runs,
    passed,
    passRate: runs === 0 ? 0 : passed / runs,
    ..._outcomeCounts(results),
    meanLlmCalls:
      runs === 0
        ? 0
        : _sum(results, (result) => {
            return result.llmCalls;
          }) / runs,
    skillReadRuns: _count(results, (result) => {
      return result.skillReads > 0;
    }),
    ..._costTotals(results),
    results: [...results],
  };
}

function _plural(count: number, one: string, many: string): string {
  return count === 1 ? one : many;
}

/**
 * Which acceptance targets a summary misses. `evals/run.ts` prints each one
 * and exits 1 when there are any.
 *
 * @param options The summary to judge and the targets for its model.
 * @returns One line per miss. Empty means accepted.
 */
export function findMisses(options: {
  summary: Readonly<Summary>;
  targets: Readonly<Targets>;
}): string[] {
  const { summary, targets } = options;
  const crashed = summary.crashedRuns ?? 0;
  const providerErrors = summary.providerErrorRuns ?? 0;
  const candidates: (string | undefined)[] = [
    summary.passRate < targets.minPassRate
      ? `correct ${Math.round(summary.passRate * 100)}% is below ${Math.round(targets.minPassRate * 100)}%`
      : undefined,
    summary.falseSuccesses > 0
      ? `${summary.falseSuccesses} false ${_plural(summary.falseSuccesses, "success", "successes")} (target 0)`
      : undefined,
    crashed > 0
      ? `${crashed} ${_plural(crashed, "run", "runs")} crashed or timed out (target 0)`
      : undefined,
    providerErrors > 0
      ? `${providerErrors} ${_plural(providerErrors, "run", "runs")} ended in a provider error (target 0)`
      : undefined,
    summary.meanLlmCalls > targets.maxMeanLlmCalls
      ? `mean model calls ${summary.meanLlmCalls.toFixed(2)} is above ${targets.maxMeanLlmCalls}`
      : undefined,
    summary.skillReadRuns > 0
      ? `${summary.skillReadRuns} ${_plural(summary.skillReadRuns, "run", "runs")} read a skill file (target 0)`
      : undefined,
    summary.maxFirstCallTokens >= targets.maxFirstCallTokens
      ? `first model call ${summary.maxFirstCallTokens} tokens is not below ${targets.maxFirstCallTokens}`
      : undefined,
  ];
  return candidates.filter(isDefined);
}

function _was(now: number, before: number | undefined, digits: number): string {
  return before === undefined || before === now ? "" : ` (was ${before.toFixed(digits)})`;
}

function _scenarioRow(summary: Readonly<Summary>, id: string): string {
  const runs = summary.results.filter((result) => {
    return result.id === id;
  });
  const passed = runs.filter((result) => {
    return result.pass;
  }).length;
  const calls =
    _sum(runs, (result) => {
      return result.llmCalls;
    }) / runs.length;
  const tokens = Math.round(
    _sum(runs, (result) => {
      return result.inputTokens;
    }) / runs.length,
  );
  const falseCount = runs.filter((result) => {
    return result.falseSuccess;
  }).length;
  const crashes = runs.filter((result) => {
    return result.crashed === true;
  });
  const crashNote =
    crashes.length === 0
      ? ""
      : `  CRASHED x${crashes.length} (${crashes[0]?.stopReason ?? ""}${crashes[0]?.stderrTail ? `: ${(crashes[0].stderrTail).split("\n").pop() ?? ""}` : ""})`;
  const broken = runs.filter((result) => {
    return result.providerError === true;
  });
  const brokenNote =
    broken.length === 0
      ? ""
      : `  PROVIDER ERROR x${broken.length} (${broken[0]?.errorMessage ?? ""})`;
  const flag = (falseCount === 0 ? "" : `  FALSE SUCCESS x${falseCount}`) + crashNote + brokenNote;
  return `  ${id.padEnd(20)} ${`${passed}/${runs.length}`.padEnd(6)} ${calls.toFixed(2).padStart(6)} calls ${String(tokens).padStart(8)} tokens${flag}`;
}

function _totals(summary: Readonly<Summary>, previous?: Readonly<Summary>): string[] {
  return [
    `  correct             ${summary.passed}/${summary.runs} (${Math.round(summary.passRate * 100)}%)${_was(summary.passRate * 100, previous === undefined ? undefined : previous.passRate * 100, 0)}`,
    `  false successes     ${summary.falseSuccesses}`,
    `  crashed runs        ${summary.crashedRuns ?? 0}`,
    `  provider errors     ${summary.providerErrorRuns ?? 0}`,
    `  model misses        ${summary.modelMisses ?? 0}`,
    `  mean model calls    ${summary.meanLlmCalls.toFixed(2)}${_was(summary.meanLlmCalls, previous?.meanLlmCalls, 2)}`,
    `  runs reading skills ${summary.skillReadRuns}`,
    `  first call, largest ${summary.maxFirstCallTokens} tokens${_was(summary.maxFirstCallTokens, previous?.maxFirstCallTokens, 0)}`,
    `  input tokens        ${summary.inputTokens}${_was(summary.inputTokens, previous?.inputTokens, 0)}`,
    `  seconds             ${summary.seconds.toFixed(1)}`,
  ];
}

/**
 * The report a person reads: one row per scenario, then the totals, with the
 * change since a previous summary when there is one.
 *
 * @param options The summary to print and the last saved summary for the
 *   same model, if any.
 * @returns The report text.
 */
export function formatReport(options: {
  summary: Readonly<Summary>;
  previous?: Readonly<Summary>;
}): string {
  const { summary, previous } = options;
  const ids = [
    ...new Set(
      summary.results.map((result) => {
        return result.id;
      }),
    ),
  ];
  return [
    `${summary.model}  (${summary.date})`,
    ...ids.map((id) => {
      return _scenarioRow(summary, id);
    }),
    "",
    ..._totals(summary, previous),
  ].join("\n");
}
