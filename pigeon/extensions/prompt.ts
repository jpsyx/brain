import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { PIGEON_PREAMBLE, PIGEON_RULES } from "../src/prompt/identity/identity.ts";

/**
 * Makes pi speak as Pigeon. Setting a custom preamble drops pi's "coding
 * assistant" preamble, its coding rules, and its pointer to pi's own
 * documentation. Whatever the launcher or brain appended (the acting person,
 * the channel, the response policy) is left exactly as it arrived.
 */
export default function prompt(pi: ExtensionAPI): void {
  pi.on("before_agent_start", (event) => {
    event.systemPromptOptions.customPrompt = PIGEON_PREAMBLE;
    event.systemPromptOptions.sections["rules"] = PIGEON_RULES;
  });
}
