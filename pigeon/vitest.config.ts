import { defineConfig } from "vitest/config";

/** Pigeon's tests live beside its source, extensions, scripts, and evals. */
export default defineConfig({
  test: {
    environment: "node",
    include: [
      "src/**/*.test.ts",
      "scripts/**/*.test.ts",
      "extensions/**/*.test.ts",
      "evals/**/*.test.ts",
    ],
  },
});
