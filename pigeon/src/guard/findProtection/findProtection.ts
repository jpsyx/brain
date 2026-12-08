import { isAbsolute, relative, resolve, sep } from "node:path";
import { TOOL_NAMES } from "../../tools/names.ts";

/** Directories brain generates and owns inside a workspace. */
const GENERATED_DIRS = [
  ".agents",
  ".brain",
  ".claude/skills",
  ".codex/skills",
  ".opencode/skills",
  ".opencode/plugins/brain.js",
] as const;

/**
 * Why a workspace path must not be edited by hand, and what to do instead.
 * Undefined means the path is an ordinary file. Paths outside the workspace
 * are never judged: a workspace's own skills may write elsewhere, and Pigeon
 * assumes nothing about them.
 *
 * @param options The workspace root and the path a tool wants to write.
 * @returns The reason to refuse, or undefined.
 */
export function findProtection(options: {
  root: string;
  path: string;
  platform?: NodeJS.Platform;
}): string | undefined {
  const absolute = resolve(options.root, options.path.replace(/^@/, ""));
  const platform = options.platform ?? process.platform;
  const fold = (text: string): string => {
    return platform === "darwin" || platform === "win32" ? text.toLowerCase() : text;
  };
  const inside = relative(fold(options.root), fold(absolute)).split(sep).join("/");
  if (inside === "" || inside.startsWith("..") || isAbsolute(inside)) {
    return undefined;
  }
  if (/^tasks\//.test(inside) && !inside.endsWith(".md")) {
    return `Task files are never edited by hand. Use ${TOOL_NAMES.tasksAdd}, ${TOOL_NAMES.taskUpdate}, ${TOOL_NAMES.taskComplete}, or ${TOOL_NAMES.taskDefer}.`;
  }
  if (/-lookup\.csv$/.test(inside)) {
    return "Lookup files are derived. Edit the note or record they are built from, then run `brain reindex`.";
  }
  if (/^\.config\/[^/]+\.json$/.test(inside)) {
    return "Workspace config is managed by brain. Change it with `brain config set <name>=<value>`.";
  }
  if (inside === fold("CLAUDE.md")) {
    return "CLAUDE.md is generated. Put shared context in .config/extensions/workspace.md, then run `brain skills sync`.";
  }
  if (inside === fold("AGENTS.md")) {
    return "AGENTS.md is generated. Put shared context in .config/extensions/workspace.md, then run `brain skills sync`.";
  }
  const isGenerated = GENERATED_DIRS.some((entry) => {
    const generatedDir = fold(entry);
    return inside === generatedDir || inside.startsWith(`${generatedDir}/`);
  });
  return isGenerated
    ? "This directory is generated. Change the skill's source or the workspace's extensions, then run `brain skills sync`."
    : undefined;
}
