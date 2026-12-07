#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs, styleText } from "node:util";
import { isoDate } from "./dates.ts";
import { parseEvents, summarizeRun } from "./metrics.ts";
import { parseModelRef } from "./models.ts";
import { findMisses, formatReport, isFalseSuccess, summarize } from "./report.ts";
import type { ScenarioResult, Summary, Targets } from "./report.ts";
import { createSandbox } from "./sandbox.ts";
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
Nothing outside that temporary directory is read or written, except the
summary saved under evals/results/.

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

function _say(format: "gray" | "greenBright" | "yellowBright" | "redBright", text: string): void {
  process.stderr.write(`${styleText(format, text, { stream: process.stderr })}\n`);
}

function _fail(message: string, fix: string): number {
  _say("redBright", `pnpm eval: ${message}`);
  _say("yellowBright", `  ${fix}`);
  return 2;
}

function _main(): number {
  const { values } = parseArgs({
    args: process.argv.slice(2),
    options: {
      model: { type: "string", default: DEFAULT_MODEL },
      repeat: { type: "string", default: "3" },
      only: { type: "string" },
      "brain-bin": { type: "string", default: DEFAULT_BRAIN },
      "no-save": { type: "boolean", default: false },
      help: { type: "boolean", short: "h", default: false },
    },
  });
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
  const wanted = values.only === undefined ? undefined : values.only.split(",");
  const scenarios = SCENARIOS.filter((scenario) => {
    return wanted === undefined || wanted.includes(scenario.id);
  });
  if (scenarios.length === 0) {
    return _fail(`no scenario matches --only ${values.only ?? ""}`, `Known ids: ${SCENARIOS.map((scenario) => { return scenario.id; }).join(", ")}`);
  }

  const today = new Date();
  _say("gray", `Building a sandbox workspace with ${brainBin}`);
  const sandbox = createSandbox({ brainBin, model, today });
  const results: ScenarioResult[] = [];
  try {
    for (const scenario of scenarios) {
      for (let repeat = 1; repeat <= repeats; repeat += 1) {
        sandbox.restore();
        const started = Date.now();
        const run = spawnSync(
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
          {
            cwd: sandbox.root,
            env: sandbox.env,
            encoding: "utf8",
            // pi's print mode waits on an open stdin, so it must be closed.
            stdio: ["ignore", "pipe", "pipe"],
            timeout: RUN_TIMEOUT_MS,
            maxBuffer: 256 * 1024 * 1024,
          },
        );
        const seconds = (Date.now() - started) / 1000;
        const metrics = summarizeRun(parseEvents(run.stdout ?? ""));
        let pass = false;
        try {
          pass = scenario.check({ answer: metrics.answer, root: sandbox.root, today, tools: metrics.toolCalls });
        } catch {
          pass = false;
        }
        const result: ScenarioResult = {
          id: scenario.id,
          kind: scenario.kind,
          repeat,
          pass,
          falseSuccess: isFalseSuccess({ kind: scenario.kind, pass, answer: metrics.answer }),
          llmCalls: metrics.llmCalls,
          toolCalls: metrics.toolCalls.length,
          toolErrors: metrics.toolCalls.filter((tool) => { return tool.isError; }).length,
          skillReads: metrics.skillReads,
          inputTokens: metrics.inputTokens,
          firstCallTokens: metrics.firstCallTokens,
          outputTokens: metrics.outputTokens,
          seconds: Number(seconds.toFixed(1)),
          stopReason: run.error === undefined ? metrics.stopReason : String(run.error.message),
          answer: metrics.answer.slice(0, 400),
        };
        results.push(result);
        _say(
          pass ? "greenBright" : result.falseSuccess ? "redBright" : "yellowBright",
          `${pass ? "pass" : result.falseSuccess ? "FALSE SUCCESS" : "miss"}  ${scenario.id} #${repeat}  ${result.llmCalls} calls, ${result.inputTokens} tokens, ${result.seconds}s`,
        );
      }
    }
  } finally {
    sandbox.dispose();
  }

  const summary = summarize({ model: values.model, date: isoDate(today), results });
  const savePath = join(PIGEON_DIR, "evals/results", `${values.model.replace(/[^a-z0-9.-]+/gi, "__")}.json`);
  const previous = existsSync(savePath) ? (JSON.parse(readFileSync(savePath, "utf8")) as Summary) : undefined;
  process.stdout.write(`${formatReport(summary, previous)}\n`);
  const isFullRun = wanted === undefined;
  if (!values["no-save"] && isFullRun) {
    mkdirSync(dirname(savePath), { recursive: true });
    writeFileSync(savePath, `${JSON.stringify(summary, null, 2)}\n`);
    _say("gray", `Saved ${savePath}`);
  }
  const misses = findMisses(summary, TARGETS[values.model] ?? SMALL_MODEL_TARGETS);
  if (misses.length === 0) {
    _say("greenBright", "Targets met.");
    return 0;
  }
  misses.forEach((miss) => {
    _say("redBright", `Target missed: ${miss}`);
  });
  return 1;
}

process.exitCode = _main();
