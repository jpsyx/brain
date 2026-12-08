import { defineConfig } from "vitest/config";

/** Pigeon's unit tests live beside their module; cross-tree tests live in
 * `__tests__/`. */
export default defineConfig({
  test: {
    environment: "node",
    include: [
      "src/**/*.test.ts",
      "scripts/**/*.test.ts",
      "extensions/**/*.test.ts",
      "evals/**/*.test.ts",
      "__tests__/**/*.test.ts",
    ],
  },
});
