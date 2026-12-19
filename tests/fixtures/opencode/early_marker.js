const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

module.exports = async function earlyMarkerScenario(BrainPlugin, helpers) {
  const {
    pluginPath,
    setupCaptureRoot,
    records,
    sdk,
    dispatch,
    updated,
    messageUpdated,
    partUpdated,
    idle,
    completedAssistant,
  } = helpers;

  const { temporary, root, captureFile } = setupCaptureRoot();
  const token = "11111111-1111-4111-8111-111111111111";
  const observationPath = path.join(temporary, "observations", "receiver.json");
  fs.copyFileSync(
    path.join(path.dirname(pluginPath), "receiver_observation_bridge.py"),
    path.join(root, ".brain", "hooks", "receiver_observation_bridge.py"),
  );
  if (process.env.BRAIN_LIFECYCLE_DIR) {
    for (const name of ["agent_session_start_hook.py", "agent_session_stop_hook.py"]) {
      fs.copyFileSync(
        path.join(root, ".brain", "hooks", name),
        path.join(process.env.BRAIN_LIFECYCLE_DIR, name),
      );
    }
  }
  Object.assign(process.env, {
    BRAIN_RECEIVER_JOB_TOKEN: token,
    BRAIN_RECEIVER_OBSERVATION_PATH: observationPath,
    BRAIN_INSTANCE_ID: "22222222-2222-4222-8222-222222222222",
    BRAIN_OPENCODE_RESUME_ID: "s",
  });

  const fake = sdk({
    sessions: {
      s: { id: "s" },
    },
    messages: {
      s: [
        completedAssistant([{ type: "text", text: "Resumed answer" }], {
          id: "a",
          parentID: "u",
          sessionID: "s",
        }),
      ],
    },
  });
  const plugin = await BrainPlugin({ client: fake.client, directory: root });
  const starts = records(captureFile).filter((r) => r.hook === "agent_session_start_hook.py");
  assert.equal(starts.length, 1, "seeded resume must register session start hook");
  assert.equal(starts[0].payload.session_id, "s");
  assert.equal(starts[0].payload.source, "resume");
  const marker = `Resumed prompt\n<!-- brain:receiver-job-token=${token} -->`;

  // Wrong-session traffic before session.updated must NOT accept.
  await dispatch(plugin, messageUpdated({ role: "user", id: "u-wrong", sessionID: "other" }));
  await dispatch(
    plugin,
    partUpdated({ id: "p-wrong", type: "text", messageID: "u-wrong", sessionID: "other", text: marker }),
  );
  assert.equal(fs.existsSync(observationPath), false, "wrong session must not accept");

  // Seeded resume session receives user message + text marker BEFORE session.updated.
  await dispatch(plugin, messageUpdated({ role: "user", id: "u", sessionID: "s" }));
  await dispatch(
    plugin,
    partUpdated({ id: "p1", type: "text", messageID: "u", sessionID: "s", text: marker }),
  );
  assert.equal(fs.existsSync(observationPath), true, "seeded resume must accept before session.updated");
  const facts = JSON.parse(fs.readFileSync(observationPath, "utf8"));
  assert.equal(facts.phase, "accepted");
  assert.equal(facts.session_id, "s");

  // Later session.updated + duplicate replay of the same user message must preserve acceptance.
  await dispatch(plugin, updated({ id: "s" }));
  await dispatch(plugin, messageUpdated({ role: "user", id: "u", sessionID: "s" }));
  await dispatch(plugin, messageUpdated({ role: "assistant", id: "a", parentID: "u", sessionID: "s" }));
  await dispatch(plugin, idle("s"));

  const stops = records(captureFile).filter((r) => r.hook === "agent_session_stop_hook.py");
  assert.equal(stops.length, 1, "expected exactly one stop publication");
  assert.equal(stops[0].payload.last_assistant_message, "Resumed answer");
  assert.equal(stops[0].payload.turn_id, "u");

  // Duplicate idle after publication must NOT publish again.
  await dispatch(plugin, idle("s"));
  const stopsAfter = records(captureFile).filter((r) => r.hook === "agent_session_stop_hook.py");
  assert.equal(stopsAfter.length, 1, "duplicate idle must not re-publish");
};
