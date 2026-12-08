import { describe, expect, it } from "vitest";
import { createBrainRunner, describeFailure, reportText } from "./runBrain.ts";

/**
 * Node stands in for brain: these tests are about capturing a child process.
 */
function _node(): ReturnType<typeof createBrainRunner> {
  return createBrainRunner({ cwd: process.cwd(), command: process.execPath });
}

describe("createBrainRunner", () => {
  it("captures trimmed output and a zero exit code", async () => {
    const result = await _node()(["-e", "process.stdout.write(' hello \\n')"]);
    expect(result).toEqual({ stdout: "hello", stderr: "", code: 0 });
  });

  it("resolves with the exit code and stderr when the command fails", async () => {
    const result = await _node()([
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

  it("kills a child that outlives the timeout and says so", async () => {
    const run = createBrainRunner({
      cwd: process.cwd(),
      command: process.execPath,
      timeoutMs: 300,
    });
    const result = await run(["-e", "setInterval(() => {}, 1000)"]);
    expect(result.code).toBe(1);
    expect(result.stderr).toBe("brain timed out after 300ms");
  });

  it("gives the child a closed stdin so it cannot wait for input", async () => {
    const result = await _node()([
      "-e",
      "process.stdin.on('end', () => process.stdout.write('eof')); process.stdin.resume()",
    ]);
    expect(result).toEqual({ stdout: "eof", stderr: "", code: 0 });
  });

  it("reports output over the buffer limit as a failure with a plain exit code", async () => {
    const run = createBrainRunner({
      cwd: process.cwd(),
      command: process.execPath,
      maxOutputBytes: 100,
    });
    const result = await run(["-e", "process.stdout.write('x'.repeat(10000))"]);
    expect(result.code).toBe(1);
    expect(result.stderr).toContain("more than 100 bytes");
  });

  it("names the signal when the child is killed by one", async () => {
    const result = await _node()(["-e", "process.kill(process.pid, 'SIGTERM')"]);
    expect(result.code).toBe(1);
    expect(result.stderr).toBe("brain was killed by SIGTERM");
  });

  it("reports a bare exit code instead of the failed argv", async () => {
    const result = await _node()(["-e", "process.exit(4)"]);
    expect(result).toEqual({ stdout: "", stderr: "brain exited with code 4", code: 4 });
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

describe("reportText", () => {
  it("uses stdout when brain printed there", () => {
    expect(reportText({ stdout: "out", stderr: "err", code: 0 })).toBe("out");
  });

  it("falls back to stderr, where brain writes its mutation reports", () => {
    expect(reportText({ stdout: "", stderr: "done: T1  Call the dentist", code: 0 })).toBe(
      "done: T1  Call the dentist",
    );
  });

  it("drops the persona reminder brain prints before every command", () => {
    const stderr =
      "test-user has no persona yet. run `brain persona set role=<ROLE>`\n\ndone: T1  Call the dentist\n";
    expect(reportText({ stdout: "", stderr, code: 0 })).toBe("done: T1  Call the dentist");
    expect(describeFailure({ stdout: "", stderr: `${stderr}no task matched 'T9'`, code: 1 })).toBe(
      "done: T1  Call the dentist\nno task matched 'T9'",
    );
  });

  it("is empty when brain printed nothing", () => {
    expect(reportText({ stdout: "", stderr: "", code: 0 })).toBe("");
  });
});
