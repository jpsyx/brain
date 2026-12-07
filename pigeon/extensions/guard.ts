import { realpathSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { isToolCallEventType } from "@earendil-works/pi-coding-agent";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { resolveWorkspaceRoot } from "../src/brain/root.ts";
import { findProtection } from "../src/guard/protectedPath.ts";

/** What the guard needs from the outside world. */
export type GuardDeps = { resolveRoot: (cwd: string) => string };

/**
 * The path with symbolic links resolved in its deepest existing part, so a
 * write through a link into a protected file is judged by where it lands.
 * A path that does not exist yet keeps its lexical tail.
 */
function _realPath(absolute: string): string {
  const tail: string[] = [];
  let current = absolute;
  for (;;) {
    try {
      return join(realpathSync(current), ...tail);
    } catch {
      const parent = dirname(current);
      if (parent === current) {
        return absolute;
      }
      tail.unshift(basename(current));
      current = parent;
    }
  }
}

/**
 * Refuses hand edits to files brain generates, whichever skill or request
 * led to them, and says what to use instead. A rule in the prompt can be
 * ignored; this cannot.
 *
 * It covers pi's `edit` and `write`, the only built-in tools that write
 * files (`read`, `grep`, `find`, and `ls` only read). A relative path is
 * resolved against the session directory, as pi does, and symbolic links
 * are followed. It is a backstop, not a sandbox: a shell command can still
 * write anywhere, and a link created after the check is not seen.
 *
 * @param deps How to find the workspace root.
 * @returns The extension.
 */
export function createGuardExtension(deps: GuardDeps) {
  return (pi: ExtensionAPI): void => {
    pi.on("tool_call", (event, ctx) => {
      const path = isToolCallEventType("edit", event)
        ? event.input.path
        : isToolCallEventType("write", event)
          ? event.input.path
          : undefined;
      if (path === undefined) {
        return undefined;
      }
      const root = deps.resolveRoot(ctx.cwd);
      const absolute = resolve(ctx.cwd, path.replace(/^@/, ""));
      const reason =
        findProtection({ root, path: absolute }) ??
        findProtection({ root: _realPath(root), path: _realPath(absolute) });
      return reason === undefined ? undefined : { block: true, reason };
    });
  };
}

export default createGuardExtension({
  resolveRoot: (cwd) => {
    return resolveWorkspaceRoot({ env: process.env, cwd });
  },
});
