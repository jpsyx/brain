#!/usr/bin/env node
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { runBird } from "@avandar/aiviary-core";
import { PIGEON_BRAND } from "./brand.ts";

/**
 * `pigeon`: Pigeon, brain's own agent harness on pi. Work in progress: see
 * `docs/pigeon.md`.
 *
 * Everything that makes Pigeon different lives in this directory:
 * `src/brand.ts` (how it looks), `extensions/` (its prompt, the facts it is
 * given, its tools, and its guard), `src/` (the logic those extensions call),
 * and `skills/` and `prompts/` when it has any. The launcher in
 * `@avandar/aiviary-core` hands them to pi.
 */
const packageDir = join(dirname(fileURLToPath(import.meta.url)), "..");
const { version } = JSON.parse(
  readFileSync(join(packageDir, "package.json"), "utf8"),
) as { version: string };

process.exitCode = await runBird(
  // Pigeon works inside a brain workspace, whose rendered skills are the
  // project's skills. It loads those and its own, never the skills installed
  // machine-wide for other work.
  { brand: PIGEON_BRAND, packageDir, version, skillPolicy: "own-and-project" },
  process.argv.slice(2),
);
