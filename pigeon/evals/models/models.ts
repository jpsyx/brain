const EVAL_PROVIDERS = ["ollama", "ollama-cloud"] as const;

/** Where an eval model is served. */
export type EvalProvider = (typeof EVAL_PROVIDERS)[number];

/** A model to run the evals on. */
export type EvalModel = { provider: EvalProvider; id: string };

function _isEvalProvider(provider: string): provider is EvalProvider {
  return EVAL_PROVIDERS.some((known) => {
    return known === provider;
  });
}

type Limits = {
  contextWindow: number;
  maxTokens: number;
  reasoning: boolean;
  input: string[];
};

/**
 * Limits for the models the suite is run on. Anything else gets the default.
 */
const KNOWN: Record<string, Limits> = {
  "inkling-2-mini": { contextWindow: 131072, maxTokens: 16384, reasoning: true, input: ["text", "image"] },
  "inkling-2-small": { contextWindow: 1048576, maxTokens: 32768, reasoning: true, input: ["text", "image"] },
  "gpt-oss:20b": { contextWindow: 131072, maxTokens: 16384, reasoning: true, input: ["text"] },
};

const DEFAULT_LIMITS: Limits = { contextWindow: 32768, maxTokens: 8192, reasoning: false, input: ["text"] };

/** The `models.json` shape pi reads: one provider with its model entries. */
export type ModelsFile = {
  providers: Record<
    string,
    {
      baseUrl: string;
      api: string;
      apiKey: string;
      models: (Limits & { id: string; name: string; cost: Record<string, number> })[];
    }
  >;
};

/** The `settings.json` shape pi reads: which model to start with. */
export type SettingsFile = {
  defaultProvider: string;
  defaultModel: string;
  defaultThinkingLevel: string;
};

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
  if (!_isEvalProvider(provider)) {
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
export function makeModelsFileFromEvalModel(model: Readonly<EvalModel>): ModelsFile {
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
export function makeSettingsFileFromEvalModel(model: Readonly<EvalModel>): SettingsFile {
  return {
    defaultProvider: model.provider,
    defaultModel: model.id,
    defaultThinkingLevel: "low",
  };
}
