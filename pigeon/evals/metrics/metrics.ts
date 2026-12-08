/** One tool call of a run. */
export type ToolCall = { name: string; isError: boolean; args: unknown };

/** What one headless run cost and produced. */
export type RunMetrics = {
  /** Trips around the agent loop. */
  llmCalls: number;
  toolCalls: ToolCall[];
  /**
   * Fresh, cache-read, and cache-write input tokens across every model call.
   */
  inputTokens: number;
  /**
   * Input tokens of the first model call: the prompt, the tools, and the
   * request.
   */
  firstCallTokens: number;
  outputTokens: number;
  /** Tool calls that touched a skill file. */
  skillReads: number;
  /** The text of the last assistant message. */
  answer: string;
  /** The last assistant message's stop reason, or `none`. */
  stopReason: string;
  /**
   * What the provider said when the last model call ended in an error, else
   * empty.
   */
  errorMessage: string;
};

type Json = Record<string, unknown>;

function _object(value: unknown): Json | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Json)
    : undefined;
}

function _number(value: unknown): number {
  return typeof value === "number" ? value : 0;
}

function _touchesSkill(toolName: unknown, args: unknown): boolean {
  if (typeof toolName !== "string" || !["read", "grep", "find", "ls"].includes(toolName)) {
    return false;
  }
  const path = _object(args)?.["path"];
  if (typeof path !== "string") {
    return false;
  }
  const segments = path.replace(/^@/, "").toLowerCase().split("/");
  return segments.at(-1) === "skill.md" || segments.includes("skills");
}

/**
 * Reads pi's `--mode json` output: one JSON object per line.
 *
 * @param stdout The run's standard output.
 * @returns The events, in order. Lines that are not JSON objects are skipped.
 */
export function parseEvents(stdout: string): Json[] {
  return stdout.split("\n").flatMap((line) => {
    if (line.trim() === "") {
      return [];
    }
    try {
      const event = _object(JSON.parse(line));
      return event === undefined ? [] : [event];
    } catch {
      return [];
    }
  });
}

function _recordToolStart(
  metrics: RunMetrics,
  argsById: Map<string, unknown>,
  event: Json,
): void {
  argsById.set(String(event["toolCallId"]), event["args"]);
  if (_touchesSkill(event["toolName"], event["args"])) {
    metrics.skillReads += 1;
  }
}

function _recordToolEnd(
  metrics: RunMetrics,
  argsById: ReadonlyMap<string, unknown>,
  event: Json,
): void {
  metrics.toolCalls.push({
    name: String(event["toolName"]),
    isError: event["isError"] === true,
    args: argsById.get(String(event["toolCallId"])),
  });
}

function _recordAssistantMessage(metrics: RunMetrics, message: Json): void {
  const usage = _object(message["usage"]) ?? {};
  const input = _number(usage["input"]) + _number(usage["cacheRead"]) + _number(usage["cacheWrite"]);
  if (metrics.llmCalls === 0) {
    metrics.firstCallTokens = input;
  }
  metrics.llmCalls += 1;
  metrics.inputTokens += input;
  metrics.outputTokens += _number(usage["output"]);
  metrics.stopReason = typeof message["stopReason"] === "string" ? message["stopReason"] : "none";
  metrics.errorMessage =
    metrics.stopReason === "error" && typeof message["errorMessage"] === "string"
      ? message["errorMessage"]
      : "";
  const content = Array.isArray(message["content"]) ? message["content"] : [];
  metrics.answer = content
    .flatMap((part) => {
      const block = _object(part);
      return block?.["type"] === "text" && typeof block["text"] === "string"
        ? [block["text"]]
        : [];
    })
    .join(" ")
    .trim();
}

/**
 * Turns a run's events into numbers. The runner records them with
 * `makeScenarioResultFromRun`, and the report's cost columns come from them.
 *
 * @param events The events from `parseEvents`.
 * @returns The run's metrics.
 */
export function summarizeRun(events: readonly unknown[]): RunMetrics {
  const metrics: RunMetrics = {
    llmCalls: 0,
    toolCalls: [],
    inputTokens: 0,
    firstCallTokens: 0,
    outputTokens: 0,
    skillReads: 0,
    answer: "",
    stopReason: "none",
    errorMessage: "",
  };
  const argsById = new Map<string, unknown>();
  events.forEach((raw) => {
    const event = _object(raw);
    if (event === undefined) {
      return;
    }
    if (event["type"] === "tool_execution_start") {
      _recordToolStart(metrics, argsById, event);
      return;
    }
    if (event["type"] === "tool_execution_end") {
      _recordToolEnd(metrics, argsById, event);
      return;
    }
    const message = _object(event["message"]);
    if (event["type"] === "message_end" && message?.["role"] === "assistant") {
      _recordAssistantMessage(metrics, message);
    }
  });
  return metrics;
}
