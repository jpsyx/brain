// Local pi event fixture. Loads the actual adapter and invokes its real hooks.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const [extension, session] = process.argv.slice(2);
const modulePath = path.join(process.env.BRAIN_LIFECYCLE_DIR, "brain.mjs");
fs.copyFileSync(extension, modulePath);
const register = (await import(pathToFileURL(modulePath).href)).default;
const handlers = new Map();
register({
  on: (event, handler) => {
    handlers.set(event, handler);
  },
});
const context = { sessionManager: { getSessionId: () => session } };
await handlers.get("input")({ text: "ordinary prompt" }, context);
handlers.get("message_end")({ message: {
  role: "assistant", stopReason: "stop", content: [{ type: "text", text: "  " }],
} }, context);
const refusalPath = path.join(process.env.BRAIN_LIFECYCLE_DIR, "binding-refused.json");
await handlers.get("agent_settled")({}, context);
const firstRefusal = fs.existsSync(refusalPath) ? fs.statSync(refusalPath).ino : null;
await handlers.get("agent_settled")({}, context);
const secondRefusal = fs.existsSync(refusalPath) ? fs.statSync(refusalPath).ino : null;
console.log(JSON.stringify({ firstRefusal, secondRefusal }));
