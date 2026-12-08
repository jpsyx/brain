import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { addDays, isoDate } from "../dates/dates.ts";
import { makeModelsFileFromEvalModel, makeSettingsFileFromEvalModel } from "../models/models.ts";
import type { EvalModel } from "../models/models.ts";

/** An isolated, seeded workspace that can be put back to its first state. */
export type Sandbox = {
  /** The workspace root. */
  root: string;
  /** The environment every child process must run in. */
  env: Record<string, string | undefined>;
  /** Puts the workspace and the Pigeon home back to their first state. */
  restore: () => void;
  /** Removes everything. */
  dispose: () => void;
};

const PASSED_THROUGH = new Set(["LANG", "TERM", "TMPDIR", "TZ", "SHELL", "USER", "LOGNAME"]);

const CAR_LOG = `# Car maintenance log

| Date | Service | Odometer | Notes |
| --- | --- | --- | --- |
| 2025-12-03 | Registration renewed | 41,200 | Two-year renewal |
| 2026-06-20 | Brake pads replaced | 47,950 | Front only |
| 2026-09-14 | Oil change | 50,310 | Synthetic 0W-20 |
| 2026-10-02 | Tire rotation | 50,900 | |
`;

const SUBSCRIPTIONS = `# Subscriptions

- Cloud storage: $9.99/month, renews on the 4th
- Music: $10.99/month, renews on the 19th
- Domain registrar: $18/year, renews 2027-03-11
`;

const SOURDOUGH = `# Sourdough

## Summary
Feed the starter 1:5:5 the night before. Bulk ferment about 5 hours at 24C.

## Notes
Hydration 75% works best with the bread flour from the co-op.
`;

/** What `makeSandboxEnvFromBaseEnv` needs to build the environment. */
export type SandboxEnvOptions = {
  base: Readonly<Record<string, string | undefined>>;
  home: string;
  pigeonHome: string;
  brainBin: string;
  provider: EvalModel["provider"];
};

/**
 * The environment for every process in the sandbox, made from an allowlist
 * (locale, terminal, temp dir, time zone, shell, and the PATH) rather than by
 * subtracting from the parent's, so no unrelated credential or tool setting
 * leaks in. Every home and XDG directory is pinned inside the sandbox, the
 * provider key is passed only to the hosted provider, and the brain under
 * test comes first on the PATH so the agent's own shell calls use it too.
 *
 * @param options The inherited environment, the sandbox's directories, and
 *   the provider.
 * @returns The environment.
 */
export function makeSandboxEnvFromBaseEnv(
  options: SandboxEnvOptions,
): Record<string, string | undefined> {
  const passedThrough = Object.fromEntries(
    Object.entries(options.base).filter(([key]) => {
      return PASSED_THROUGH.has(key) || key.startsWith("LC_");
    }),
  );
  return {
    ...passedThrough,
    ...(options.provider === "ollama-cloud"
      ? { OLLAMA_API_KEY: options.base["OLLAMA_API_KEY"] }
      : {}),
    HOME: options.home,
    XDG_CONFIG_HOME: join(options.home, ".config"),
    XDG_CACHE_HOME: join(options.home, ".cache"),
    XDG_DATA_HOME: join(options.home, ".local/share"),
    XDG_STATE_HOME: join(options.home, ".local/state"),
    PIGEON_HOME: options.pigeonHome,
    NO_COLOR: "1",
    PATH: [dirname(options.brainBin), options.base["PATH"] ?? ""].join(delimiter),
  };
}

function _seed(options: { root: string; today: Date; brain: (args: string[]) => void }): void {
  const { root, today, brain } = options;
  const due = (days: number): string => {
    return `--due=${isoDate(addDays({ date: today, days }))}`;
  };
  const add = (...args: string[]): void => {
    brain(["tasks", "add", ...args, "--json"]);
  };
  add("--name=Call the dentist", "--priority=p1", "--type=personal", due(0), "--duration=10");
  add("--name=Renew car registration", "--priority=p2", "--type=personal", due(-5));
  add("--name=Draft Q1 budget", "--priority=p0", "--type=work|mit", due(1), "--duration=60");
  add("--name=Buy birthday gift for Sam", "--priority=p3", "--type=personal", due(6));
  add("--name=Review insurance policy", "--priority=p2", "--type=finance");
  add("--name=Send invoice to Acme", "--priority=p1", "--type=work", due(2), "--hard-deadline");
  add("--name=Water plants", "--priority=p3", "--habit", "--interval=1", "--unit=days");
  brain(["project", "new", "work__launch-newsletter", "--title=Launch the newsletter", "--priority=p1", "--status=in-progress"]);
  brain(["project", "new", "personal__plan-spring-trip", "--title=Plan the spring trip", "--priority=p3"]);
  brain(["project", "new", "work__migrate-billing", "--title=Migrate billing", "--priority=p2", "--status=done"]);
  mkdirSync(join(root, "areas/home"), { recursive: true });
  mkdirSync(join(root, "areas/finance"), { recursive: true });
  mkdirSync(join(root, "resources/cooking/sourdough"), { recursive: true });
  writeFileSync(join(root, "areas/home/car-maintenance.md"), CAR_LOG);
  writeFileSync(join(root, "areas/finance/subscriptions.md"), SUBSCRIPTIONS);
  writeFileSync(join(root, "resources/cooking/sourdough/notes.md"), SOURDOUGH);
  writeFileSync(join(root, "scratch.md"), "buy stamps\nidea: write an onboarding checklist for new clients\n");
  brain(["reindex"]);
}

/** Runs one brain command. The default runs the real binary. */
export type BrainRunner = (args: string[], cwd: string, env: Record<string, string | undefined>) => void;

/** What `createSandbox` needs. */
export type CreateSandboxOptions = {
  brainBin: string;
  model: Readonly<EvalModel>;
  today?: Date;
  parentDir?: string;
  run?: BrainRunner;
};

/**
 * Builds a throwaway workspace in a temporary home, seeds it only through
 * brain commands and a few invented notes, and snapshots the whole home.
 * The home, the XDG directories, and the agenda markdown directory (which
 * brain otherwise places in the machine-shared `/tmp`) all point inside the
 * sandbox before anything is seeded, so the real workspace and settings are
 * never used. It is not a filesystem sandbox: every brain call also writes
 * its usual log under `/tmp`, and a process can still reach any path the user
 * can.
 *
 * Brain decides what "today" is from the local clock, so seed dates come from
 * `options.today` and callers must pass the real current date (the default).
 * If setup fails the temporary folder is removed and the error rethrown.
 *
 * @param options The brain binary under test, the model, and optionally the
 *   date to seed around, the parent of the temporary folder, and a command
 *   runner.
 * @returns The sandbox.
 */
export function createSandbox(options: CreateSandboxOptions): Sandbox {
  const sandboxRoot = realpathSync(
    mkdtempSync(join(options.parentDir ?? tmpdir(), "pigeon-eval-")),
  );
  try {
    return _build(sandboxRoot, options);
  } catch (error) {
    rmSync(sandboxRoot, { recursive: true, force: true });
    throw error;
  }
}

function _writePigeonHome(pigeonHome: string, model: Readonly<EvalModel>): void {
  rmSync(pigeonHome, { recursive: true, force: true });
  mkdirSync(join(pigeonHome, "agent"), { recursive: true });
  writeFileSync(
    join(pigeonHome, "agent/models.json"),
    JSON.stringify(makeModelsFileFromEvalModel(model), null, 2),
  );
  writeFileSync(
    join(pigeonHome, "agent/settings.json"),
    JSON.stringify(makeSettingsFileFromEvalModel(model), null, 2),
  );
}

type WorkspaceSetupOptions = {
  brain: (args: string[], cwd: string) => void;
  home: string;
  root: string;
  agenda: string;
  today: Date;
};

function _setUpWorkspace(options: WorkspaceSetupOptions): void {
  const { brain, home, root, agenda, today } = options;
  brain(["workspace", "create", "--name", "scratch", "--root", root], home);
  brain(["-w", "scratch", "workspace", "repair", "--manifest", "--local-user-id", "test-user"], home);
  brain(["-w", "scratch", "env", "set", `agenda_markdown_dir=${agenda}`], home);
  _seed({
    root,
    today,
    brain: (args) => {
      brain(args, root);
    },
  });
}

function _build(
  sandboxRoot: string,
  options: Omit<CreateSandboxOptions, "parentDir">,
): Sandbox {
  const home = join(sandboxRoot, "home");
  const root = join(home, "scratch");
  const agenda = join(home, "agenda");
  const snapshot = join(sandboxRoot, "snapshot");
  const pigeonHome = join(sandboxRoot, "pigeon-home");
  mkdirSync(home, { recursive: true });
  mkdirSync(agenda, { recursive: true });
  _writePigeonHome(pigeonHome, options.model);
  const env = makeSandboxEnvFromBaseEnv({
    base: process.env,
    home,
    pigeonHome,
    brainBin: options.brainBin,
    provider: options.model.provider,
  });
  const run: BrainRunner =
    options.run ??
    ((args, cwd, runEnv) => {
      execFileSync(options.brainBin, args, { cwd, env: runEnv, stdio: ["ignore", "pipe", "pipe"] });
    });
  _setUpWorkspace({
    brain: (args, cwd) => {
      run(args, cwd, env);
    },
    home,
    root,
    agenda,
    today: options.today ?? new Date(),
  });
  cpSync(home, snapshot, { recursive: true });
  return {
    root,
    env,
    restore: () => {
      rmSync(home, { recursive: true, force: true });
      cpSync(snapshot, home, { recursive: true });
      _writePigeonHome(pigeonHome, options.model);
    },
    dispose: () => {
      rmSync(sandboxRoot, { recursive: true, force: true });
    },
  };
}
