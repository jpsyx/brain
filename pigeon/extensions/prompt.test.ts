import { describe, expect, it } from "vitest";
import { PIGEON_PREAMBLE, PIGEON_RULES } from "../src/prompt/identity.ts";
import { createFakePi } from "../src/testing/fakePi.ts";
import prompt from "./prompt.ts";

describe("the prompt extension", () => {
  it("replaces pi's preamble, adds the rules, and leaves launch instructions alone", async () => {
    const pi = createFakePi();
    prompt(pi.api);
    const event = {
      systemPromptOptions: {
        customPrompt: undefined as string | undefined,
        sections: {} as Record<string, string>,
        appendSystemPrompt: "actor and channel policy from the launcher",
      },
    };

    await pi.emit("before_agent_start", event);

    expect(event.systemPromptOptions.customPrompt).toBe(PIGEON_PREAMBLE);
    expect(event.systemPromptOptions.sections["rules"]).toBe(PIGEON_RULES);
    expect(event.systemPromptOptions.appendSystemPrompt).toBe(
      "actor and channel policy from the launcher",
    );
  });
});
