import { describe, expect, it } from "vitest";
import { makeModelsFileFromEvalModel, makeSettingsFileFromEvalModel, parseModelRef } from "./models.ts";

describe("parseModelRef", () => {
  it("splits provider and model, keeping colons in the model id", () => {
    expect(parseModelRef("ollama/inkling-2-mini")).toEqual({ provider: "ollama", id: "inkling-2-mini" });
    expect(parseModelRef("ollama-cloud/gpt-oss:20b")).toEqual({ provider: "ollama-cloud", id: "gpt-oss:20b" });
  });

  it("explains an unknown provider or a missing model", () => {
    expect(parseModelRef("openai/gpt")).toEqual({
      error: 'unknown provider "openai": use ollama/<model> or ollama-cloud/<model>',
    });
    expect(parseModelRef("ollama/")).toEqual({
      error: expect.stringContaining("ollama/<model>"),
    });
    expect(parseModelRef("inkling-2-mini")).toEqual({
      error: expect.stringContaining("ollama/<model>"),
    });
  });
});

describe("makeModelsFileFromEvalModel", () => {
  it("points a local model at the local Ollama endpoint with a placeholder key", () => {
    expect(makeModelsFileFromEvalModel({ provider: "ollama", id: "inkling-2-mini" })).toEqual({
      providers: {
        ollama: {
          baseUrl: "http://localhost:11434/v1",
          api: "openai-completions",
          apiKey: "ollama",
          models: [expect.objectContaining({ id: "inkling-2-mini" })],
        },
      },
    });
  });

  it("names the key variable for the cloud and never the key itself", () => {
    const file = makeModelsFileFromEvalModel({ provider: "ollama-cloud", id: "inkling-2-small" });
    expect(JSON.stringify(file)).toContain('"apiKey":"$OLLAMA_API_KEY"');
    expect(JSON.stringify(file)).toContain("https://ollama.com/v1");
  });

  it("gives an unknown model conservative limits", () => {
    const file = makeModelsFileFromEvalModel({ provider: "ollama", id: "some-new-model" });
    expect(file.providers["ollama"]?.models[0]).toMatchObject({ contextWindow: 32768, reasoning: false });
  });
});

describe("makeSettingsFileFromEvalModel", () => {
  it("selects the model and keeps thinking low", () => {
    expect(makeSettingsFileFromEvalModel({ provider: "ollama", id: "inkling-2-mini" })).toEqual({
      defaultProvider: "ollama",
      defaultModel: "inkling-2-mini",
      defaultThinkingLevel: "low",
    });
  });
});
