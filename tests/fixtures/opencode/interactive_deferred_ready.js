const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const readReceipt = (receiptPath) => JSON.parse(fs.readFileSync(receiptPath, "utf8"));

module.exports = async function interactiveDeferredReadyScenario(BrainPlugin, helpers) {
  const { sdk, dispatch, created, idle, messageUpdated } = helpers;
  const directory = process.env.BRAIN_ROOT;
  const lifecycleDir = process.env.BRAIN_LIFECYCLE_DIR;
  const nonce = process.env.BRAIN_LAUNCH_NONCE;
  assert(directory, "BRAIN_ROOT is required");
  assert(lifecycleDir, "BRAIN_LIFECYCLE_DIR is required");
  const readyPath = path.join(lifecycleDir, "ready");
  const receiptPath = path.join(lifecycleDir, "binding-receipt.json");
  const mode = process.env.TEST_READY_TRIGGER || "busy";

  if (mode === "new_rotation_stale_pending") {
    const fake = sdk({
      sessions: {
        "root-s1": { id: "root-s1" },
        "root-s2": { id: "root-s2" },
        "root-s3": { id: "root-s3" },
      },
    });
    const plugin = await BrainPlugin({ client: fake.client, directory });

    // 1. Fresh S1 binds immediately, defers ready.
    await dispatch(plugin, created({ id: "root-s1" }));
    assert.equal(readReceipt(receiptPath).session_id, "root-s1");
    assert.equal(readReceipt(receiptPath).launch_nonce, nonce);
    assert.equal(fs.existsSync(readyPath), false, "S1 session.created must defer ready");

    // 2. /new rotates to S2 BEFORE S1 ever went busy.
    await dispatch(plugin, created({ id: "root-s2" }));
    assert.equal(readReceipt(receiptPath).session_id, "root-s2");
    assert.equal(fs.existsSync(readyPath), false, "S2 session.created must still defer ready before first turn");

    // 3. Stale S1 events (busy, assistant message.updated, idle) MUST NOT publish ready
    //    or rotate binding-receipt.json / SQLite backwards to abandoned S1!
    await dispatch(plugin, {
      type: "session.status",
      properties: { sessionID: "root-s1", status: { type: "busy" } },
    });
    await dispatch(
      plugin,
      messageUpdated({ id: "asst-s1", sessionID: "root-s1", role: "assistant" }),
    );
    await dispatch(plugin, idle("root-s1"));
    assert.equal(
      fs.existsSync(readyPath),
      false,
      "stale S1 events after /new rotation to S2 must never publish ready",
    );
    assert.equal(
      readReceipt(receiptPath).session_id,
      "root-s2",
      "stale S1 events must never rotate binding-receipt.json backwards from S2 to S1",
    );

    // 4. Active S2 busy publishes one-shot launch-level ready.
    await dispatch(plugin, {
      type: "session.status",
      properties: { sessionID: "root-s2", status: { type: "busy" } },
    });
    assert.equal(fs.existsSync(readyPath), true, "active S2 busy must publish ready");
    assert.equal(fs.readFileSync(readyPath, "utf8"), "opencode\n");

    // 5. Subsequent /new rotation to S3 AFTER readyPublished is true must NOT defer ready
    //    (and must NOT spawn a redundant deferred hook on S3 busy).
    fs.unlinkSync(readyPath);
    await dispatch(plugin, created({ id: "root-s3" }));
    assert.equal(readReceipt(receiptPath).session_id, "root-s3");
    assert.equal(
      fs.existsSync(readyPath),
      true,
      "post-ready /new rotation must not defer ready again",
    );
    fs.unlinkSync(readyPath);
    await dispatch(plugin, {
      type: "session.status",
      properties: { sessionID: "root-s3", status: { type: "busy" } },
    });
    assert.equal(
      fs.existsSync(readyPath),
      false,
      "post-ready S3 busy must not re-invoke start hook redundantly",
    );
    assert.deepEqual(fake.logs, []);
    return;
  }

  if (mode === "new_rotation_concurrent_race") {
    const fake = sdk({
      sessions: {
        "root-s1": { id: "root-s1" },
        "root-s2": { id: "root-s2" },
      },
    });
    const plugin = await BrainPlugin({ client: fake.client, directory });

    await dispatch(plugin, created({ id: "root-s1" }));
    assert.equal(readReceipt(receiptPath).session_id, "root-s1");
    assert.equal(fs.existsSync(readyPath), false);

    // Fire S2 creation and S1 busy concurrently across distinct session chains.
    await Promise.all([
      dispatch(plugin, created({ id: "root-s2" })),
      dispatch(plugin, {
        type: "session.status",
        properties: { sessionID: "root-s1", status: { type: "busy" } },
      }),
    ]);
    assert.equal(
      readReceipt(receiptPath).session_id,
      "root-s2",
      "serialized root start hooks must never let S1 busy overwrite S2 receipt",
    );
    assert.equal(fs.existsSync(readyPath), false, "abandoned S1 busy must not publish ready");

    await dispatch(plugin, {
      type: "session.status",
      properties: { sessionID: "root-s2", status: { type: "busy" } },
    });
    assert.equal(fs.existsSync(readyPath), true);
    assert.equal(readReceipt(receiptPath).session_id, "root-s2");
    assert.deepEqual(fake.logs, []);
    return;
  }

  if (mode === "skill_deferred_ready") {
    const fake = sdk({
      sessions: {
        "root-skill": { id: "root-skill" },
      },
    });
    const plugin = await BrainPlugin({ client: fake.client, directory });

    await dispatch(plugin, created({ id: "root-skill" }));
    assert.equal(
      fs.existsSync(readyPath),
      false,
      "fresh skill session.created must defer lifecycle/ready under grant.lock",
    );
    await dispatch(plugin, {
      type: "session.status",
      properties: { sessionID: "root-skill", status: { type: "busy" } },
    });
    assert.equal(
      fs.existsSync(readyPath),
      true,
      "fresh skill session.status=busy must publish lifecycle/ready",
    );
    assert.equal(fs.readFileSync(readyPath, "utf8"), "opencode\n");
    assert.deepEqual(fake.logs, []);
    return;
  }

  if (mode === "revoked_before_busy") {
    const fake = sdk({
      sessions: {
        "root-interactive": { id: "root-interactive" },
      },
    });
    const plugin = await BrainPlugin({ client: fake.client, directory });

    await dispatch(plugin, created({ id: "root-interactive" }));
    assert.equal(readReceipt(receiptPath).session_id, "root-interactive");
    assert.equal(fs.existsSync(readyPath), false);

    // Revoke grant.json between session.created and session.status=busy.
    fs.unlinkSync(path.join(lifecycleDir, "grant.json"));
    await dispatch(plugin, {
      type: "session.status",
      properties: { sessionID: "root-interactive", status: { type: "busy" } },
    });
    assert.equal(
      fs.existsSync(readyPath),
      false,
      "revoked grant between session.created and busy must never publish lifecycle/ready",
    );
    assert.deepEqual(fake.logs, []);
    return;
  }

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
  assert.equal(readReceipt(receiptPath).session_id, "root-interactive");
  assert.equal(readReceipt(receiptPath).launch_nonce, nonce);
  assert.equal(
    fs.existsSync(readyPath),
    false,
    "fresh interactive OpenCode must NOT publish lifecycle/ready on session.created before Home->Session transition finishes",
  );

  // 3. Once the active turn starts (`session.status=busy` / assistant `message.updated`)
  //    or finishes (`session.idle` fallback), lifecycle/ready is published atomically.
  if (mode === "idle") {
    await dispatch(plugin, idle("root-interactive"));
  } else if (mode === "assistant") {
    await dispatch(
      plugin,
      messageUpdated({
        id: "asst-1",
        sessionID: "root-interactive",
        role: "assistant",
      }),
    );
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
