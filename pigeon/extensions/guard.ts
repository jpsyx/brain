import { realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isToolCallEventType } from "@earendil-works/pi-coding-agent";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRootResolver } from "../src/brain/root/root.ts";
import { findProtection } from "../src/guard/findProtection/findProtection.ts";

/** What the guard needs from the outside world. */
export type GuardDeps = {
  getRootFromCwd: (cwd: string) => string;
  /** The home directory a leading `~` means. Defaults to the real one. */
  homeDir?: () => string;
  /** The platform whose case rules apply. Defaults to the real one. */
  platform?: NodeJS.Platform;
};

const UNICODE_SPACES = /[\u00A0\u2000-\u200A\u202F\u205F\u3000]/g;

/**
 * Where pi's `edit` and `write` will actually act: the same normalization
 * pi applies (unicode spaces, `@`, `~`, `file://`), then resolution against
 * the session directory.
 */
function _toolPath(input: string, cwd: string, home: string): string {
  const spaced = input.replace(UNICODE_SPACES, " ");
  const unprefixed = spaced.startsWith("@") ? spaced.slice(1) : spaced;
  const path =
    unprefixed === "~"
      ? home
      : unprefixed.startsWith("~/")
        ? join(home, unprefixed.slice(2))
        : /^file:\/\//.test(unprefixed)
          ? fileURLToPath(unprefixed)
          : unprefixed;
  return isAbsolute(path) ? resolve(path) : resolve(cwd, path);
}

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
      return join(realpathSync.native(current), ...tail);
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
      const root = deps.getRootFromCwd(ctx.cwd);
      let absolute: string;
      try {
        absolute = _toolPath(path, ctx.cwd, (deps.homeDir ?? homedir)());
      } catch {
        return { block: true, reason: `The path ${path} could not be understood, so it was not written.` };
      }
      const platform = deps.platform;
      const reason =
        findProtection({ root, path: absolute, platform }) ??
        findProtection({ root: _realPath(root), path: _realPath(absolute), platform });
      return reason === undefined ? undefined : { block: true, reason };
    });
  };
}

/** The guard extension wired to the real workspace root. */
export default createGuardExtension({
  getRootFromCwd: defaultRootResolver,
});
