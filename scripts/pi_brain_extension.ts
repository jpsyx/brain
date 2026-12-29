// Brain lifecycle bridge for pi.
//
// Frontend event details stay here. Brain's existing Python hooks own session
// rotation, attribution, deduplication, and response publication.
//
// Loaded with `pi -e <this file>`, so it runs before project trust is resolved
// and never depends on the workspace being trusted.

import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const hookLog = (event, reason) => {
  try {
    const logsDir = path.join(os.homedir(), ".cache", "brain", "logs");
    fs.mkdirSync(logsDir, { recursive: true, mode: 0o700 });
    try { fs.chmodSync(logsDir, 0o700); } catch {}
    const raw = (process.env.BRAIN_WORKSPACE || "global").toLowerCase();
    const slug = raw.replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 48).replace(/-+$/, "") || "global";
    const now = new Date();
    const date = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
    const file = path.join(logsDir, `${date}T00-00-00__hook__${slug}__daily.log`);
    const kind = process.env.BRAIN_AGENT_KIND || "unknown";
    fs.appendFileSync(file, `${now.toISOString()} hook event=${event} reason=${reason} frontend=${kind}\n`, { mode: 0o600 });
    try { fs.chmodSync(file, 0o600); } catch {}
  } catch {}
};

const RUNTIME_ENVIRONMENT = [
  "PATH",
  "HOME",
  "TMPDIR",
  "TMP",
  "TEMP",
  "LANG",
  "LC_ALL",
  "LC_CTYPE",
];

const BRAIN_ENVIRONMENT = [
  "BRAIN_WORKSPACE_ID",
  "BRAIN_WORKSPACE",
  "BRAIN_ROOT",
  "BRAIN_ACTOR_ID",
  "BRAIN_CHANNEL",
  "BRAIN_AGENT_KIND",
  "BRAIN_INSTANCE_ID",
  "BRAIN_PID",
  "BRAIN_STATE_DB",
  "BRAIN_RESPONSE_DIR",
  "BRAIN_RESPONSE_ID",
  "BRAIN_RECEIVER_JOB_TOKEN",
  "BRAIN_RECEIVER_OBSERVATION_PATH",
  "BRAIN_LIFECYCLE_DIR",
  "BRAIN_LAUNCH_NONCE",
];

const hookEnvironment = () =>
  Object.fromEntries(
    Object.entries(process.env).filter(
      ([name, value]) =>
        value !== undefined &&
        (BRAIN_ENVIRONMENT.includes(name) || RUNTIME_ENVIRONMENT.includes(name)),
    ),
  );

const hookPath = (name) => {
  const bundle = process.env.BRAIN_LIFECYCLE_DIR;
  if (bundle !== undefined) {
    return path.isAbsolute(bundle) ? path.join(bundle, name) : undefined;
  }
  const root = process.env.BRAIN_ROOT;
  if (!root) return undefined;
  return `${root}/.brain/hooks/${name}`;
};

const runHook = (hook, payload) =>
  new Promise((resolve) => {
    let child;
    try {
      child = spawn("python3", [hook], {
        stdio: ["pipe", "ignore", "ignore"],
        env: hookEnvironment(),
      });
    } catch {
      resolve(false);
      return;
    }
    child.on("error", () => resolve(false));
    child.on("close", (code) => resolve(code === 0));
    child.stdin.on("error", () => {});
    try {
      child.stdin.end(JSON.stringify(payload));
    } catch {
      resolve(false);
    }
  });

const grantIsCurrent = (dir) => {
  const nonce = process.env.BRAIN_LAUNCH_NONCE;
  if (!dir || !nonce || !path.isAbsolute(dir)) return false;
  try {
    const myUid = typeof process.getuid === "function" ? process.getuid() : null;
    const dirSt = fs.lstatSync(dir);
    if (!dirSt.isDirectory() || dirSt.isSymbolicLink() || (myUid !== null && dirSt.uid !== myUid)) return false;
    const grantPath = path.join(dir, "grant.json");
    const openFlags =
      fs.constants.O_RDONLY |
      (fs.constants.O_NOFOLLOW ?? 0) |
      (fs.constants.O_NONBLOCK ?? 0);
    const fd = fs.openSync(grantPath, openFlags);
    let raw;
    try {
      const st = fs.fstatSync(fd);
      if (!st.isFile() || st.nlink !== 1 || st.size > 16384 || (st.mode & 0o777) !== 0o600 || (myUid !== null && st.uid !== myUid)) return false;
      raw = fs.readFileSync(fd, "utf8");
    } finally {
      fs.closeSync(fd);
    }
    const grant = JSON.parse(raw);
    if (!grant || grant.schema_version !== 2 || grant.launch_nonce !== nonce) return false;
    if (!Number.isInteger(grant.generation) || grant.generation < 1) return false;
    const role = grant.role;
    const channel = process.env.BRAIN_CHANNEL;
    if (!["manual", "skill", "receiver"].includes(role)) return false;
    if ((role === "manual" || role === "skill") && channel !== "interactive") return false;
    if (role === "receiver" && channel === "interactive") return false;
    const lockSt = fs.lstatSync(path.join(path.dirname(dir), "owner.lock"));
    if (!lockSt.isFile() || lockSt.isSymbolicLink() || (myUid !== null && lockSt.uid !== myUid)) return false;
    if (`${lockSt.dev}:${lockSt.ino}` !== grant.owner_lock_id) return false;
    if (grant.workspace_id !== process.env.BRAIN_WORKSPACE_ID) return false;
    if (grant.actor_id !== process.env.BRAIN_ACTOR_ID) return false;
    if (grant.channel !== channel) return false;
    if (grant.frontend !== process.env.BRAIN_AGENT_KIND) return false;
    if (role !== "skill") {
      if (!process.env.BRAIN_INSTANCE_ID || grant.instance_id !== process.env.BRAIN_INSTANCE_ID) return false;
      const pid = Number(process.env.BRAIN_PID);
      if (!Number.isInteger(pid) || pid <= 0 || grant.pid !== pid) return false;
    }
    if (role === "receiver" && (!process.env.BRAIN_RESPONSE_ID || grant.response_id !== process.env.BRAIN_RESPONSE_ID)) return false;
    return true;
  } catch {
    return false;
  }
};

const invokeHook = async (ctx, operation, hook, payload) => {
  if (!hook) {
    hookLog("pi", "missing-hook-path");
    return false;
  }
  const lifecycleDir = process.env.BRAIN_LIFECYCLE_DIR;
  if (lifecycleDir && !grantIsCurrent(lifecycleDir)) {
    hookLog("pi", `${operation}-grant-revoked`);
    return false;
  }
  let ok = false;
  try {
    ok = await runHook(hook, payload);
  } catch (error) {
    hookLog("pi", `${operation}-${error?.constructor?.name ?? "Error"}`);
  }
  if (ok) {
    hookLog("pi", `${operation}-ok`);
    return true;
  }
  hookLog("pi", `${operation}-failed`);
  // A lifecycle failure must never surface as a crash inside the session.
  try {
    ctx?.ui?.notify?.(`Brain lifecycle integration failed: ${operation}`, "error");
  } catch {
    // Notification failures cannot safely be recovered inside an event hook.
  }
  return false;
};

// The receiver marks an authenticated prompt with a terminal comment carrying
// the job token Brain issued for that turn. Anything else is ordinary input.
const exactReceiverMarker = (value) => {
  const token = process.env.BRAIN_RECEIVER_JOB_TOKEN;
  if (typeof value !== "string" || typeof token !== "string" || !token) return false;
  const lines = value.replace(/\r?\n$/, "").split(/\r?\n/);
  return lines.at(-1) === `<!-- brain:receiver-job-token=${token} -->`;
};

const assistantText = (message) => {
  if (message?.role !== "assistant") return undefined;
  if (message.stopReason === "error" || message.stopReason === "aborted") return undefined;
  const text = (Array.isArray(message.content) ? message.content : [])
    .filter((block) => block?.type === "text" && typeof block.text === "string")
    .map((block) => block.text)
    .filter((block) => block.length > 0)
    .join("\n\n");
  return text.trim() ? text : undefined;
};

const sessionIdOf = (ctx) => {
  try {
    const id = ctx?.sessionManager?.getSessionId?.();
    return typeof id === "string" && id ? id : undefined;
  } catch {
    return undefined;
  }
};

export default function (pi) {
  // The turn's latest publishable assistant text, cleared once published so a
  // second settle cannot republish the same answer.
  let pendingAnswer;
  // A successful textless turn still needs ownership protection at settlement.
  let pendingStop = false;
  // The turn id Brain's observation bridge accepted for the current receiver
  // prompt, so progress observations stay inside one authorized turn.
  let acceptedTurnId;

  pi.on("session_start", async (event, ctx) => {
    const sessionId = sessionIdOf(ctx);
    if (!sessionId) { hookLog("pi", "session-start-no-session"); return; }
    pendingAnswer = undefined;
    pendingStop = false;
    acceptedTurnId = undefined;
    await invokeHook(ctx, "session_start_bridge", hookPath("agent_session_start_hook.py"), {
      session_id: sessionId,
      source: event?.reason ?? "startup",
    });
  });

  pi.on("input", async (event, ctx) => {
    const sessionId = sessionIdOf(ctx);
    acceptedTurnId = undefined;
    pendingAnswer = undefined;
    pendingStop = false;
    if (!sessionId || !exactReceiverMarker(event?.text)) return;
    const turnId = randomUUID();
    const accepted = await invokeHook(
      ctx,
      "receiver_acceptance_bridge",
      hookPath("receiver_observation_bridge.py"),
      {
        hook_event_name: "UserPromptSubmit",
        session_id: sessionId,
        turn_id: turnId,
        prompt: event.text,
      },
    );
    if (accepted) acceptedTurnId = turnId;
  });

  pi.on("message_end", (event) => {
    const message = event?.message;
    if (message?.role === "assistant" && message.stopReason !== "error" && message.stopReason !== "aborted") {
      pendingStop = true;
    }
    const text = assistantText(event?.message);
    if (text) pendingAnswer = text;
  });

  pi.on("tool_execution_end", async (event, ctx) => {
    const sessionId = sessionIdOf(ctx);
    if (!sessionId || !acceptedTurnId || typeof event?.toolCallId !== "string") return;
    await invokeHook(
      ctx,
      "receiver_progress_bridge",
      hookPath("receiver_observation_bridge.py"),
      {
        hook_event_name: "PostToolUse",
        session_id: sessionId,
        turn_id: acceptedTurnId,
        tool_use_id: event.toolCallId,
      },
    );
  });

  // `agent_settled` is the one event that means pi will not continue on its
  // own: no retry, no compaction, no queued follow-up left.
  pi.on("agent_settled", async (_event, ctx) => {
    const sessionId = sessionIdOf(ctx);
    const answer = pendingAnswer;
    if (!sessionId || !pendingStop) { hookLog("pi", "settled-incomplete"); return; }
    pendingAnswer = undefined;
    pendingStop = false;
    await invokeHook(ctx, "session_stop_bridge", hookPath("agent_session_stop_hook.py"), {
      session_id: sessionId,
      last_assistant_message: answer,
    });
  });

  // Readiness is published exclusively by agent_session_start_hook.py inside
  // the SQLite BEGIN IMMEDIATE boundary after root session start validation.
}
