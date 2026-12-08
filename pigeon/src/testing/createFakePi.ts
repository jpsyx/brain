import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

type Handler = (event: unknown, ctx: unknown) => unknown;

/** A tool as an extension registered it, loosely typed for tests. */
export type FakeTool = {
  name: string;
  description: string;
  parameters: unknown;
  prepareArguments?: (args: unknown) => unknown;
  execute: (
    toolCallId: string,
    params: unknown,
    signal: undefined,
    onUpdate: undefined,
    ctx: { cwd: string },
  ) => Promise<{ content: { type: string; text: string }[] }>;
};

/** What a fake pi recorded. */
export type FakePi = {
  api: ExtensionAPI;
  tools: FakeTool[];
  emit: (name: string, event: unknown, ctx?: unknown) => Promise<unknown[]>;
};

/**
 * The two parts of pi's extension API that Pigeon's extensions use, recorded
 * so a test can fire an event or call a tool.
 *
 * @returns The fake and what it recorded.
 */
export function createFakePi(): FakePi {
  const handlers = new Map<string, Handler[]>();
  const tools: FakeTool[] = [];
  const api = {
    on: (name: string, handler: Handler): void => {
      handlers.set(name, [...(handlers.get(name) ?? []), handler]);
    },
    registerTool: (tool: FakeTool): void => {
      tools.push(tool);
    },
  } as unknown as ExtensionAPI;
  return {
    api,
    tools,
    emit: async (name, event, ctx = {}) => {
      const results: unknown[] = [];
      for (const handler of handlers.get(name) ?? []) {
        results.push(await handler(event, ctx));
      }
      return results;
    },
  };
}
