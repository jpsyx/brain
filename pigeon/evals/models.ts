/** A model to run the evals on. */
export type EvalModel = { provider: "ollama" | "ollama-cloud"; id: string };

type Limits = {
  contextWindow: number;
  maxTokens: number;
  reasoning: boolean;
  input: string[];
};

/** Limits for the models the suite is run on. Anything else gets the default. */
const KNOWN: Readonly<Record<string, Limits>> = {
  "inkling-2-mini": { contextWindow: 131072, maxTokens: 16384, reasoning: true, input: ["text", "image"] },
  "inkling-2-small": { contextWindow: 1048576, maxTokens: 32768, reasoning: true, input: ["text", "image"] },
  "gpt-oss:20b": { contextWindow: 131072, maxTokens: 16384, reasoning: true, input: ["text"] },
};

const DEFAULT_LIMITS: Limits = { contextWindow: 32768, maxTokens: 8192, reasoning: false, input: ["text"] };

const ENDPOINTS = {
  ollama: { baseUrl: "http://localhost:11434/v1", apiKey: "ollama" },
  "ollama-cloud": { baseUrl: "https://ollama.com/v1", apiKey: "$OLLAMA_API_KEY" },
} as const;

/**
 * Reads `provider/model`.
 *
 * @param ref For example `ollama/inkling-2-mini`.
 * @returns The model, or an error to show.
 */
export function parseModelRef(ref: string): EvalModel | { error: string } {
  const slash = ref.indexOf("/");
  const provider = slash === -1 ? "" : ref.slice(0, slash);
  const id = slash === -1 ? "" : ref.slice(slash + 1);
  if (slash === -1 || id === "") {
    return { error: `"${ref}" is not provider/model: use ollama/<model> or ollama-cloud/<model>` };
  }
  if (provider !== "ollama" && provider !== "ollama-cloud") {
    return { error: `unknown provider "${provider}": use ollama/<model> or ollama-cloud/<model>` };
  }
  return { provider, id };
}

/**
 * The `models.json` for the temporary Pigeon home. The cloud entry names the
 * environment variable that holds the key. The key itself is never written.
 *
 * @param model The model to run.
 * @returns The file's content.
 */
export function buildModelsFile(model: Readonly<EvalModel>): object {
  const endpoint = ENDPOINTS[model.provider];
  const limits = KNOWN[model.id] ?? DEFAULT_LIMITS;
  return {
    providers: {
      [model.provider]: {
        baseUrl: endpoint.baseUrl,
        api: "openai-completions",
        apiKey: endpoint.apiKey,
        models: [
          {
            id: model.id,
            name: model.id,
            ...limits,
            cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
          },
        ],
      },
    },
  };
}

/**
 * The `settings.json` for the temporary Pigeon home.
 *
 * @param model The model to run.
 * @returns The file's content.
 */
export function buildSettingsFile(model: Readonly<EvalModel>): object {
  return {
    defaultProvider: model.provider,
    defaultModel: model.id,
    defaultThinkingLevel: "low",
  };
}
