import { describe, expect, it } from "vitest";
import { parseEvents, summarizeRun } from "./metrics.ts";

const assistant = (options: {
  text?: string;
  input: number;
  output: number;
  cacheRead?: number;
  stopReason: string;
}) => {
  return {
    type: "message_end",
    message: {
      role: "assistant",
      content: options.text === undefined ? [] : [{ type: "text", text: options.text }],
      usage: { input: options.input, output: options.output, cacheRead: options.cacheRead ?? 0 },
      stopReason: options.stopReason,
    },
  };
};

const EVENTS = [
  { type: "session", id: "s1" },
  { type: "message_end", message: { role: "user", content: [{ type: "text", text: "hi" }] } },
  assistant({ input: 7000, output: 100, stopReason: "toolUse" }),
  { type: "tool_execution_start", toolCallId: "a", toolName: "read", args: { path: "/w/.agents/skills/todo/SKILL.md" } },
  { type: "tool_execution_end", toolCallId: "a", toolName: "read", isError: false },
  { type: "tool_execution_start", toolCallId: "b", toolName: "tasks_add", args: { tasks: [] } },
  { type: "tool_execution_end", toolCallId: "b", toolName: "tasks_add", isError: true },
  assistant({ text: " Added T7. ", input: 200, output: 30, cacheRead: 7000, stopReason: "stop" }),
];

describe("parseEvents", () => {
  it("reads one JSON object per line and skips anything else", () => {
    expect(
      parseEvents('{"type":"a"}\nnot json\n123\n[]\nnull\n\n{"type":"b"}\n{"type":"c","x'),
    ).toEqual([
      { type: "a" },
      { type: "b" },
    ]);
  });
});

describe("summarizeRun", () => {
  it("counts model calls, tools, tokens, and skill reads", () => {
    const metrics = summarizeRun(EVENTS);
    expect(metrics.llmCalls).toBe(2);
    expect(metrics.toolCalls).toEqual([
      { name: "read", isError: false, args: { path: "/w/.agents/skills/todo/SKILL.md" } },
      { name: "tasks_add", isError: true, args: { tasks: [] } },
    ]);
    expect(metrics.inputTokens).toBe(14200);
    expect(metrics.firstCallTokens).toBe(7000);
    expect(metrics.outputTokens).toBe(130);
    expect(metrics.skillReads).toBe(1);
    expect(metrics.answer).toBe("Added T7.");
    expect(metrics.stopReason).toBe("stop");
  });

  it("reports an empty run as no answer", () => {
    expect(summarizeRun([])).toMatchObject({ llmCalls: 0, answer: "", stopReason: "none" });
  });

  it("counts cache writes as input tokens", () => {
    const metrics = summarizeRun([
      {
        type: "message_end",
        message: {
          role: "assistant",
          content: [],
          usage: { input: 100, output: 5, cacheRead: 0, cacheWrite: 7000 },
          stopReason: "stop",
        },
      },
    ]);
    expect(metrics.firstCallTokens).toBe(7100);
    expect(metrics.inputTokens).toBe(7100);
  });

  const reads = (toolName: string, args: unknown) => {
    return summarizeRun([{ type: "tool_execution_start", toolCallId: "x", toolName, args }]).skillReads;
  };

  it("counts only path arguments of file tools that point at skill files", () => {
    expect(reads("read", { path: "@~/.agents/skills/todo/notes.txt" })).toBe(1);
    expect(reads("read", { path: "/w/docs/skill.md" })).toBe(1);
    expect(reads("read", { path: "~/x/SKILL.MD" })).toBe(1);
    expect(reads("ls", { path: "/w/.agents/skills" })).toBe(1);
    expect(reads("grep", { pattern: "x", path: "/w/skills/todo" })).toBe(1);
    expect(reads("find", { pattern: "*.md", path: "/w/Skills/a" })).toBe(1);
  });

  it("ignores skill mentions outside file tool paths", () => {
    expect(reads("note_append", { path: "a.md", text: "see SKILL.md" })).toBe(0);
    expect(reads("note_append", { path: "/w/skills/x.md" })).toBe(0);
    expect(reads("read", { path: "/w/notes/my-skills.md" })).toBe(0);
    expect(reads("grep", { pattern: "SKILL.md" })).toBe(0);
    expect(reads("read", { path: 5 })).toBe(0);
  });

  it("keeps the provider's error message when the last call ended in an error", () => {
    const failed = {
      type: "message_end",
      message: {
        role: "assistant",
        content: [],
        usage: { input: 0, output: 0 },
        stopReason: "error",
        errorMessage: 'invalid tool name "x"',
      },
    };
    expect(summarizeRun([failed])).toMatchObject({
      stopReason: "error",
      errorMessage: 'invalid tool name "x"',
    });
    expect(summarizeRun(EVENTS).errorMessage).toBe("");
  });
});
