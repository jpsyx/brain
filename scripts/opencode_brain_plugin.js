// Brain lifecycle bridge for OpenCode.
//
// Frontend event and SDK details stay here. Brain's existing Python hooks own
// session rotation, attribution, deduplication, and response publication.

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

const MAX_CORRELATION_ENTRIES = 32;

const sessionIdFrom = (event) => {
  const properties = event?.properties ?? {};
  return (
    properties.sessionID ??
    properties.session_id ??
    properties.part?.sessionID ??
    properties.info?.sessionID ??
    properties.info?.id
  );
};

const isRootSession = (info) => !info?.parentID && !info?.parentId;

const hookEnvironment = () =>
  Object.fromEntries(
    Object.entries(process.env).filter(
      ([name, value]) =>
        value !== undefined &&
        (BRAIN_ENVIRONMENT.includes(name) || RUNTIME_ENVIRONMENT.includes(name)),
    ),
  );

const runHook = async (hook, payload, extraArgs = []) => {
  const child = Bun.spawn(["python3", hook, ...extraArgs], {
    stdin: "pipe",
    stdout: "ignore",
    stderr: "ignore",
    env: hookEnvironment(),
  });
  child.stdin.write(JSON.stringify(payload));
  child.stdin.end();
  const exitCode = await child.exited;
  if (exitCode !== 0) throw new Error("Brain lifecycle hook failed");
};

const hookPath = (name) => {
  const bundle = process.env.BRAIN_LIFECYCLE_DIR;
  if (bundle !== undefined) {
    return path.isAbsolute(bundle) ? path.join(bundle, name) : undefined;
  }
  const root = process.env.BRAIN_ROOT;
  if (!root) return undefined;
  return `${root}/.brain/hooks/${name}`;
};

const completedAssistantText = (messages, requiredParentID) => {
  const message = [...messages].reverse().find((candidate) => {
    const info = candidate?.info;
    return (
      info?.role === "assistant" &&
      info.error == null &&
      info.time?.completed !== undefined &&
      info.time?.completed !== null &&
      (requiredParentID === undefined || info.parentID === requiredParentID)
    );
  });
  if (!message) return undefined;
  const text = (Array.isArray(message.parts) ? message.parts : [])
    .filter(
      (part) =>
        part?.type === "text" &&
        typeof part.text === "string" &&
        !part.ignored &&
        !part.synthetic,
    )
    .map((part) => part.text)
    .filter((part) => part.length > 0)
    .join("\n\n");
  return text.trim() ? text : undefined;
};

const responseData = (response) =>
  response && Object.prototype.hasOwnProperty.call(response, "data") ? response.data : response;

const logFailure = async (client, operation) => {
  hookLog("opencode", operation);
  try {
    await client.app.log({
      body: {
        service: "brain",
        level: "error",
        message: "OpenCode Brain lifecycle integration failed",
        extra: { operation },
      },
    });
  } catch {
    // OpenCode logging failures cannot safely be recovered inside an event hook.
  }
};

const invokeHook = async (client, operation, hook, payload, extraArgs = []) => {
  if (!hook) {
    hookLog("opencode", "missing-hook-path");
    return false;
  }
  const lifecycleDir = process.env.BRAIN_LIFECYCLE_DIR;
  if (lifecycleDir && !grantIsCurrent(lifecycleDir)) {
    hookLog("opencode", `${operation}-grant-revoked`);
    return false;
  }
  try {
    await runHook(hook, payload, extraArgs);
    hookLog("opencode", `${operation}-ok`);
    return true;
  } catch (error) {
    hookLog("opencode", `${operation}-${error?.constructor?.name ?? "Error"}`);
    await logFailure(client, operation);
    return false;
  }
};

const boundedSet = (values, key, value) => {
  values.delete(key);
  values.set(key, value);
  while (values.size > MAX_CORRELATION_ENTRIES) {
    values.delete(values.keys().next().value);
  }
};

const exactReceiverMarker = (value) => {
  const token = process.env.BRAIN_RECEIVER_JOB_TOKEN;
  if (typeof value !== "string" || typeof token !== "string" || !token) return false;
  const withoutTerminalNewline = value.replace(/\r?\n$/, "");
  const lines = withoutTerminalNewline.split(/\r?\n/);
  return lines.at(-1) === `<!-- brain:receiver-job-token=${token} -->`;
};

const handleIdle = async (
  client,
  directory,
  sessionID,
  acceptedSessions,
  publishedReceiverTurns,
) => {
  const isReceiver = Boolean(process.env.BRAIN_RECEIVER_JOB_TOKEN);
  const acceptedTurn = acceptedSessions.get(sessionID);
  if (isReceiver) {
    if (typeof acceptedTurn !== "string") return;
    if (publishedReceiverTurns.get(sessionID) === acceptedTurn) return;
  }

  let info;
  try {
    info = responseData(
      await client.session.get({ path: { id: sessionID }, query: { directory } }),
    );
  } catch {
    await logFailure(client, "session_lookup");
    return;
  }
  if (!info || typeof info !== "object" || typeof info.id !== "string" || info.id !== sessionID) {
    await logFailure(client, "session_lookup_response");
    return;
  }
  if (typeof info.directory === "string" && info.directory !== directory) {
    return;
  }
  if (!isRootSession(info)) return;

  let messages;
  try {
    messages = responseData(
      await client.session.messages({ path: { id: sessionID }, query: { directory } }),
    );
  } catch {
    await logFailure(client, "message_lookup");
    return;
  }
  if (!Array.isArray(messages)) {
    await logFailure(client, "message_lookup_response");
    return;
  }
  const message = completedAssistantText(messages, isReceiver ? acceptedTurn : undefined);
  if (!message) return;
  const payload = {
    session_id: sessionID,
    last_assistant_message: message,
  };
  if (isReceiver) {
    payload.turn_id = acceptedTurn;
  }
  const ok = await invokeHook(
    client,
    "session_stop_bridge",
    hookPath("agent_session_stop_hook.py"),
    payload,
  );
  if (ok && isReceiver) {
    boundedSet(publishedReceiverTurns, sessionID, acceptedTurn);
  }
};

const grantIsCurrent = (lifecycleDir) => {
  const nonce = process.env.BRAIN_LAUNCH_NONCE;
  if (!lifecycleDir || !nonce || !path.isAbsolute(lifecycleDir)) return false;
  try {
    const myUid = typeof process.getuid === "function" ? process.getuid() : null;
    const dirSt = fs.lstatSync(lifecycleDir);
    if (!dirSt.isDirectory() || dirSt.isSymbolicLink() || (myUid !== null && dirSt.uid !== myUid)) return false;
    const grantPath = path.join(lifecycleDir, "grant.json");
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
    if (!grant || grant.schema_version !== 1 || grant.launch_nonce !== nonce) return false;
    if (!Number.isInteger(grant.generation) || grant.generation < 1) return false;
    const role = grant.role;
    const channel = process.env.BRAIN_CHANNEL;
    if (!["manual", "skill", "receiver"].includes(role)) return false;
    if ((role === "manual" || role === "skill") && channel !== "interactive") return false;
    if (role === "receiver" && channel === "interactive") return false;
    const lockSt = fs.lstatSync(path.join(path.dirname(lifecycleDir), "owner.lock"));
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

export const BrainPlugin = async ({ client, directory }) => {
  // Readiness (`lifecycle/ready`) is published exclusively by
  // agent_session_start_hook.py inside its SQLite BEGIN IMMEDIATE boundary
  // after verifying grant.json, BRAIN_LAUNCH_NONCE, live owner.lock flock,
  // and accepted root session start. Never write ready on plugin load.
  const rootSessions = new Map();
  const pendingReadySessions = new Map();
  const resumeSeed =
    typeof process.env.BRAIN_OPENCODE_RESUME_ID === "string"
      ? process.env.BRAIN_OPENCODE_RESUME_ID.trim()
      : "";
  let currentRootSessionID = resumeSeed.length > 0 ? resumeSeed : null;
  let readyPublished = false;
  let startHookChain = Promise.resolve();

  const serializeStartHook = (task) => {
    const next = startHookChain.catch(() => {}).then(task);
    startHookChain = next;
    return next;
  };

  const isFreshInteractive = () =>
    process.env.BRAIN_CHANNEL === "interactive" && resumeSeed.length === 0;

  const publishDeferredReady = async (sessionID) => {
    if (
      !sessionID ||
      readyPublished ||
      sessionID !== currentRootSessionID ||
      pendingReadySessions.get(sessionID) !== true
    ) {
      return;
    }
    if (rootSessions.get(sessionID) !== true) {
      pendingReadySessions.delete(sessionID);
      return;
    }
    await serializeStartHook(async () => {
      if (
        readyPublished ||
        sessionID !== currentRootSessionID ||
        pendingReadySessions.get(sessionID) !== true ||
        rootSessions.get(sessionID) !== true
      ) {
        return;
      }
      const ok = await invokeHook(
        client,
        "session_start_bridge",
        hookPath("agent_session_start_hook.py"),
        { session_id: sessionID, source: "startup" },
      );
      if (ok) {
        readyPublished = true;
        pendingReadySessions.clear();
      }
    });
  };
  if (resumeSeed.length > 0) {
    boundedSet(rootSessions, resumeSeed, true);
    const ok = await serializeStartHook(() =>
      invokeHook(
        client,
        "session_start_bridge",
        hookPath("agent_session_start_hook.py"),
        { session_id: resumeSeed, source: "resume" },
      ),
    );
    if (ok) {
      readyPublished = true;
    }
  }
  const userMessages = new Map();
  const seenUserMessages = new Map();
  const currentUserMessages = new Map();
  const assistantMessages = new Map();
  const acceptedSessions = new Map();
  const publishedReceiverTurns = new Map();
  const sessionChains = new Map();

  const serializeForSession = (sessionID, task) => {
    if (typeof sessionID !== "string" || !sessionID) {
      return Promise.resolve().then(task);
    }
    const previous = sessionChains.get(sessionID) ?? Promise.resolve();
    const next = previous.catch(() => {}).then(task);
    sessionChains.set(sessionID, next);
    next.finally(() => {
      if (sessionChains.get(sessionID) === next) {
        sessionChains.delete(sessionID);
      }
    });
    return next;
  };

  const handleEvent = async ({ event }) => {
    const sessionID = sessionIdFrom(event);

    if (event.type === "session.created") {
      if (!sessionID) return;
      const root = isRootSession(event.properties?.info);
      boundedSet(rootSessions, sessionID, root);
      if (!root) {
        pendingReadySessions.delete(sessionID);
        acceptedSessions.delete(sessionID);
        currentUserMessages.delete(sessionID);
        return;
      }
      currentRootSessionID = sessionID;
      pendingReadySessions.clear();
      const deferReady = isFreshInteractive() && !readyPublished;
      if (deferReady) {
        boundedSet(pendingReadySessions, sessionID, true);
      }
      await serializeStartHook(async () => {
        if (sessionID !== currentRootSessionID || rootSessions.get(sessionID) !== true) {
          return;
        }
        const effectiveDefer = isFreshInteractive() && !readyPublished;
        const ok = await invokeHook(
          client,
          "session_start_bridge",
          hookPath("agent_session_start_hook.py"),
          effectiveDefer
            ? { session_id: sessionID, source: "startup", ready: false }
            : { session_id: sessionID, source: "startup" },
        );
        if (ok && !effectiveDefer) {
          readyPublished = true;
          pendingReadySessions.clear();
        }
      });
      return;
    }

    if (event.type === "session.status") {
      if (sessionID && event.properties?.status?.type === "busy") {
        await publishDeferredReady(sessionID);
      }
      return;
    }

    if (event.type === "session.updated") {
      const info = event.properties?.info;
      if (!sessionID || typeof info?.id !== "string" || info.id !== sessionID) return;
      const root = isRootSession(info);
      boundedSet(rootSessions, sessionID, root);
      if (!root) {
        pendingReadySessions.delete(sessionID);
        if (currentRootSessionID === sessionID) {
          currentRootSessionID = null;
        }
        acceptedSessions.delete(sessionID);
        currentUserMessages.delete(sessionID);
      }
      return;
    }

    if (event.type === "message.updated") {
      const info = event.properties?.info;
      if (
        info?.role === "user" &&
        typeof info.id === "string" &&
        typeof info.sessionID === "string" &&
        rootSessions.get(info.sessionID) === true
      ) {
        if (currentUserMessages.get(info.sessionID) === info.id) {
          return;
        }
        if (seenUserMessages.get(info.id) === info.sessionID) {
          return;
        }
        acceptedSessions.delete(info.sessionID);
        publishedReceiverTurns.delete(info.sessionID);
        boundedSet(userMessages, info.id, info.sessionID);
        boundedSet(seenUserMessages, info.id, info.sessionID);
        boundedSet(currentUserMessages, info.sessionID, info.id);
      } else if (
        info?.role === "assistant" &&
        typeof info.id === "string" &&
        typeof info.sessionID === "string" &&
        rootSessions.get(info.sessionID) === true
      ) {
        if (
          typeof info.parentID === "string" &&
          userMessages.get(info.parentID) === info.sessionID
        ) {
          boundedSet(assistantMessages, info.id, {
            sessionID: info.sessionID,
            userMessageID: info.parentID,
          });
        }
        await publishDeferredReady(info.sessionID);
      }
      return;
    }

    if (event.type === "message.part.updated") {
      const part = event.properties?.part;
      if (
        part?.type !== "text" ||
        typeof part.messageID !== "string" ||
        typeof part.sessionID !== "string" ||
        userMessages.get(part.messageID) !== part.sessionID ||
        currentUserMessages.get(part.sessionID) !== part.messageID ||
        !exactReceiverMarker(part.text)
      ) {
        return;
      }
      if (acceptedSessions.get(part.sessionID) === part.messageID) {
        return;
      }
      const accepted = await invokeHook(
        client,
        "receiver_acceptance_bridge",
        hookPath("receiver_observation_bridge.py"),
        {
          hook_event_name: "UserPromptSubmit",
          session_id: part.sessionID,
          turn_id: part.messageID,
          prompt: part.text,
        },
        ["--require-write"],
      );
      if (accepted) boundedSet(acceptedSessions, part.sessionID, part.messageID);
      return;
    }

    if (event.type === "session.idle" && sessionID) {
      await publishDeferredReady(sessionID);
      await handleIdle(client, directory, sessionID, acceptedSessions, publishedReceiverTurns);
    }
  };

  return {
    event: (payload) => serializeForSession(sessionIdFrom(payload?.event), () => handleEvent(payload)),
    "tool.execute.after": (input) =>
      serializeForSession(input?.sessionID, async () => {
        const acceptedUserMessage = acceptedSessions.get(input?.sessionID);
        const assistantMessage = assistantMessages.get(input?.messageID);
        if (
          typeof acceptedUserMessage !== "string" ||
          assistantMessage?.sessionID !== input.sessionID ||
          assistantMessage?.userMessageID !== acceptedUserMessage
        ) {
          return;
        }
        await invokeHook(
          client,
          "receiver_progress_bridge",
          hookPath("receiver_observation_bridge.py"),
          {
            hook_event_name: "PostToolUse",
            session_id: input.sessionID,
            turn_id: acceptedUserMessage,
            tool_use_id:
              typeof input.callID === "string"
                ? input.callID
                : typeof input.messageID === "string"
                  ? input.messageID
                  : null,
          },
          ["--require-write"],
        );
      }),
  };
};
