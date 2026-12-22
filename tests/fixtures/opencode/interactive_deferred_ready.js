const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

module.exports = async function interactiveDeferredReadyScenario(BrainPlugin, helpers) {
  const { sdk, dispatch, created, idle } = helpers;
  const directory = process.env.BRAIN_ROOT;
  const lifecycleDir = process.env.BRAIN_LIFECYCLE_DIR;
  assert(directory, "BRAIN_ROOT is required");
  assert(lifecycleDir, "BRAIN_LIFECYCLE_DIR is required");
  const readyPath = path.join(lifecycleDir, "ready");
  const receiptPath = path.join(lifecycleDir, "binding-receipt.json");
  const mode = process.env.TEST_READY_TRIGGER || "busy";

  const fake = sdk({
    sessions: {
      "root-interactive": { id: "root-interactive" },
    },
  });
  const plugin = await BrainPlugin({ client: fake.client, directory });

  // 1. Child session created + busy must never bind or publish ready.
  await dispatch(plugin, created({ id: "child-session", parentID: "root-interactive" }));
  await dispatch(plugin, {
    type: "session.status",
    properties: { sessionID: "child-session", status: { type: "busy" } },
  });
  assert.equal(fs.existsSync(readyPath), false, "child session must never publish ready");
  assert.equal(fs.existsSync(receiptPath), false, "child session must never bind receipt");

  // 2. Fresh interactive root session.created binds SQLite & receipt immediately,
  //    but MUST NOT publish lifecycle/ready before OpenCode finishes transitioning
  //    from Home `/` to `/session/<id>` (signaled by active turn start).
  await dispatch(plugin, created({ id: "root-interactive" }));
  assert.equal(
    fs.existsSync(receiptPath),
    true,
    "root session.created must still bind session receipt immediately",
  );
  assert.equal(
    fs.existsSync(readyPath),
    false,
    "fresh interactive OpenCode must NOT publish lifecycle/ready on session.created before Home->Session transition finishes",
  );

  // 3. Once the active turn starts (`session.status=busy`) or finishes (`session.idle` fallback),
  //    lifecycle/ready is published atomically through the real start hook.
  if (mode === "idle") {
    await dispatch(plugin, idle("root-interactive"));
  } else {
    await dispatch(plugin, {
      type: "session.status",
      properties: { sessionID: "root-interactive", status: { type: "busy" } },
    });
  }
  assert.equal(
    fs.existsSync(readyPath),
    true,
    `fresh interactive OpenCode must publish lifecycle/ready on ${mode}`,
  );
  assert.equal(fs.readFileSync(readyPath, "utf8"), "opencode\n");
  assert.deepEqual(fake.logs, []);
};
