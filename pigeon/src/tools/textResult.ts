/** What every Pigeon tool returns: text for the model and nothing else. */
export type TextResult = {
  content: { type: "text"; text: string }[];
  details: undefined;
};

/**
 * Wraps text as a tool result.
 *
 * @param text What the model should read.
 * @returns The result.
 */
export function textResult(text: string): TextResult {
  return { content: [{ type: "text", text }], details: undefined };
}
