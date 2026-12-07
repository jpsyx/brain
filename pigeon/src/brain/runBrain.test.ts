import { describe, expect, it } from "vitest";
import { createBrainRunner, describeFailure } from "./runBrain.ts";

/** Node stands in for brain: these tests are about capturing a child process. */
const node = (): ReturnType<typeof createBrainRunner> => {
  return createBrainRunner({ cwd: process.cwd(), command: process.execPath });
};

describe("createBrainRunner", () => {
  it("captures trimmed output and a zero exit code", async () => {
    const result = await node()(["-e", "process.stdout.write(' hello \\n')"]);
    expect(result).toEqual({ stdout: "hello", stderr: "", code: 0 });
  });

  it("resolves with the exit code and stderr when the command fails", async () => {
    const result = await node()([
      "-e",
      "process.stderr.write('bad flag'); process.exit(3)",
    ]);
    expect(result).toEqual({ stdout: "", stderr: "bad flag", code: 3 });
  });

  it("reports a missing command instead of throwing", async () => {
    const run = createBrainRunner({
      cwd: process.cwd(),
      command: "definitely-not-a-command-xyz",
    });
    const result = await run([]);
    expect(result.code).toBe(1);
    expect(result.stderr).toContain("ENOENT");
  });
});

describe("describeFailure", () => {
  it("prefers stderr, then stdout, then the exit code", () => {
    expect(describeFailure({ stdout: "out", stderr: "err", code: 2 })).toBe("err");
    expect(describeFailure({ stdout: "out", stderr: "", code: 2 })).toBe("out");
    expect(describeFailure({ stdout: "", stderr: "", code: 2 })).toBe(
      "brain exited with code 2",
    );
  });
});
