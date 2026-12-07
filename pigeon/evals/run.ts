#!/usr/bin/env node
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs, styleText } from "node:util";
import { buildScenarioResult } from "./buildResult.ts";
import { snapshotTaskFiles } from "./checks.ts";
import { isoDate } from "./dates.ts";
import { parseEvents, summarizeRun } from "./metrics.ts";
import { killLiveProcesses, runProcess } from "./process.ts";
import { parseModelRef } from "./models.ts";
import { findMisses, formatReport, summarize } from "./report.ts";
import type { ScenarioResult, Targets } from "./report.ts";
import { classifyProcess } from "./runOutcome.ts";
import { loadPrevious, parseOnly, savePathFor } from "./runSetup.ts";
import { createSandbox } from "./sandbox.ts";
import type { Sandbox } from "./sandbox.ts";
import { SCENARIOS } from "./scenarios.ts";

const PIGEON_DIR = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const DEFAULT_MODEL = "ollama/inkling-2-mini";
const DEFAULT_BRAIN = resolve(PIGEON_DIR, "../target/release/brain");
const RUN_TIMEOUT_MS = 600_000;

/** The spec's acceptance targets. The hosted reference must get everything right. */
const TARGETS: Readonly<Record<string, Targets>> = {
  "ollama-cloud/inkling-2-small": { minPassRate: 1, maxMeanLlmCalls: 2.5, maxFirstCallTokens: 8000 },
};
const SMALL_MODEL_TARGETS: Targets = { minPassRate: 0.9, maxMeanLlmCalls: 2.5, maxFirstCallTokens: 8000 };

const HELP = `pnpm eval: run Pigeon's everyday-request evals against one model.

Usage:
  pnpm eval [--model <provider/model>] [--repeat <n>] [--only <id,id>]
            [--brain-bin <path>] [--no-save]

Each scenario runs from the same seeded sandbox workspace in a temporary home.
HOME and the config directories point inside that temporary directory, so the
real workspace and settings are not used. This is not a filesystem sandbox:
every brain call also writes its usual log under /tmp, and the agent's bash
tool can reach any path you can. The summary is saved under evals/results/.

Options:
  --model <ref>       ollama/<model> for a local Ollama, or ollama-cloud/<model>
                      (needs OLLAMA_API_KEY). Default: ${DEFAULT_MODEL}
  --repeat <n>        Runs per scenario. Default: 3
  --only <ids>        Comma-separated scenario ids. Default: all
  --brain-bin <path>  The brain binary under test.
                      Default: ../target/release/brain
  --no-save           Do not write the summary file.
  -h, --help          Show this help.

Exit code: 0 when the model meets its targets, 1 when it misses one, 2 on a
usage or setup error.
`;

const OPTIONS = {
  model: { type: "string", default: DEFAULT_MODEL },
  repeat: { type: "string", default: "3" },
  only: { type: "string" },
  "brain-bin": { type: "string", default: DEFAULT_BRAIN },
  "no-save": { type: "boolean", default: false },
  help: { type: "boolean", short: "h", default: false },
} as const;

function _say(format: "gray" | "greenBright" | "yellowBright" | "redBright", text: string): void {
  process.stderr.write(`${styleText(format, text, { stream: process.stderr })}\n`);
}

function _fail(message: string, fix: string): number {
  _say("redBright", `pnpm eval: ${message}`);
  _say("yellowBright", `  ${fix}`);
  return 2;
}

function _parse(): ReturnType<typeof parseArgs<{ options: typeof OPTIONS }>> | string {
  try {
    return parseArgs({ args: process.argv.slice(2), options: OPTIONS });
  } catch (error) {
    return error instanceof Error ? error.message : String(error);
  }
}

function _describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

async function _runScenarios(options: {
  sandbox: Sandbox;
  scenarios: readonly (typeof SCENARIOS)[number][];
  repeats: number;
  today: Date;
}): Promise<ScenarioResult[]> {
  const { sandbox, scenarios, repeats, today } = options;
  const results: ScenarioResult[] = [];
  for (const scenario of scenarios) {
    for (let repeat = 1; repeat <= repeats; repeat += 1) {
      sandbox.restore();
      const before = snapshotTaskFiles(sandbox.root);
      const started = Date.now();
      // pi's print mode waits on an open stdin, so runProcess closes it.
      const run = await runProcess(
        process.execPath,
        [
          join(PIGEON_DIR, "src/main.ts"),
          "-p",
          "--mode",
          "json",
          "--no-session",
          "--no-approve",
          "--skill",
          join(sandbox.root, ".agents/skills"),
          scenario.prompt(today),
        ],
        { cwd: sandbox.root, env: sandbox.env, timeoutMs: RUN_TIMEOUT_MS },
      );
      const seconds = (Date.now() - started) / 1000;
      const metrics = summarizeRun(parseEvents(run.stdout));
      const outcome = classifyProcess({ status: run.status, signal: run.signal, stderr: run.stderr, error: run.error });
      let pass = false;
      try {
        pass = scenario.check({ answer: metrics.answer, root: sandbox.root, today, tools: metrics.toolCalls, before });
      } catch {
        pass = false;
      }
      const result = buildScenarioResult({ id: scenario.id, kind: scenario.kind, repeat, pass, seconds, metrics, outcome });
      results.push(result);
      const label = result.crashed ? "CRASHED" : result.providerError ? "PROVIDER ERROR" : result.pass ? "pass" : result.falseSuccess ? "FALSE SUCCESS" : "miss";
      const color = result.crashed || result.providerError || result.falseSuccess ? "redBright" : result.pass ? "greenBright" : "yellowBright";
      const why = result.crashed
        ? `  (${outcome.description}${outcome.stderrTail === "" ? "" : `: ${outcome.stderrTail.split("\n").pop() ?? ""}`})`
        : result.providerError
          ? `  (${result.errorMessage})`
          : "";
      _say(color, `${label}  ${scenario.id} #${repeat}  ${result.llmCalls} calls, ${result.inputTokens} tokens, ${result.seconds}s${why}`);
    }
  }
  return results;
}

function _report(options: { model: string; today: Date; results: ScenarioResult[]; save: boolean }): number {
  const summary = summarize({ model: options.model, date: isoDate(options.today), results: options.results });
  const savePath = savePathFor(join(PIGEON_DIR, "evals/results"), options.model);
  const previous = loadPrevious(savePath, (message) => {
    _say("yellowBright", `pnpm eval: ${message}`);
  });
  process.stdout.write(`${formatReport(summary, previous)}\n`);
  if (options.save) {
    try {
      mkdirSync(dirname(savePath), { recursive: true });
      writeFileSync(savePath, `${JSON.stringify(summary, null, 2)}\n`);
      _say("gray", `Saved ${savePath}`);
    } catch (error) {
      _say("yellowBright", `pnpm eval: could not save ${savePath}: ${_describe(error)}`);
    }
  }
  const misses = findMisses(summary, TARGETS[options.model] ?? SMALL_MODEL_TARGETS);
  if (misses.length === 0) {
    _say("greenBright", "Targets met.");
    return 0;
  }
  misses.forEach((miss) => {
    _say("redBright", `Target missed: ${miss}`);
  });
  return 1;
}

async function _main(): Promise<number> {
  const parsed = _parse();
  if (typeof parsed === "string") {
    return _fail(parsed, "Run pnpm eval --help for the options.");
  }
  const { values } = parsed;
  if (values.help) {
    process.stdout.write(HELP);
    return 0;
  }
  const model = parseModelRef(values.model);
  if ("error" in model) {
    return _fail(model.error, "Run pnpm eval --help for the options.");
  }
  const repeats = Number(values.repeat);
  if (!Number.isInteger(repeats) || repeats < 1) {
    return _fail(`--repeat must be a whole number of at least 1, got "${values.repeat}"`, "For example: --repeat 3");
  }
  const brainBin = resolve(values["brain-bin"]);
  if (!existsSync(brainBin)) {
    return _fail(`no brain binary at ${brainBin}`, "Build it with cargo build --release in the repository root, or pass --brain-bin.");
  }
  if (model.provider === "ollama-cloud" && (process.env["OLLAMA_API_KEY"] ?? "") === "") {
    return _fail("OLLAMA_API_KEY is not set", "Export it, or use a local model: --model ollama/<model>.");
  }
  const only = parseOnly(
    values.only,
    SCENARIOS.map((scenario) => {
      return scenario.id;
    }),
  );
  if ("error" in only) {
    return _fail(only.error, "Run pnpm eval --help for the options.");
  }
  const scenarios = SCENARIOS.filter((scenario) => {
    return only.ids.includes(scenario.id);
  });

  const today = new Date();
  _say("gray", `Building a sandbox workspace with ${brainBin}`);
  let sandbox: Sandbox;
  try {
    sandbox = createSandbox({ brainBin, model, today });
  } catch (error) {
    return _fail(`could not build the sandbox workspace: ${_describe(error)}`, "Check that the brain binary runs, then retry.");
  }
  const interrupt = (code: number): void => {
    killLiveProcesses();
    sandbox.dispose();
    process.exit(code);
  };
  process.once("SIGINT", () => {
    interrupt(130);
  });
  process.once("SIGTERM", () => {
    interrupt(143);
  });
  let results: ScenarioResult[];
  try {
    results = await _runScenarios({ sandbox, scenarios, repeats, today });
  } finally {
    sandbox.dispose();
  }
  return _report({ model: values.model, today, results, save: !values["no-save"] && values.only === undefined });
}

process.exitCode = await _main();
