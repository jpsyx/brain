import { describe, expect, it } from "vitest";
import { runProcess } from "./process.ts";

const node = process.execPath;

describe("runProcess", () => {
  it("captures output and the exit status", async () => {
    const result = await runProcess({
      command: node,
      args: ["-e", "console.log('hi');console.error('oops');process.exit(4)"],
      cwd: process.cwd(),
      env: process.env,
      timeoutMs: 10_000,
    });
    expect(result).toMatchObject({ status: 4, stdout: "hi\n", stderr: "oops\n" });
    expect(result.error).toBeUndefined();
  });
  it("kills the whole process group on timeout", async () => {
    const script =
      "const {spawn}=require('node:child_process');" +
      "const c=spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{stdio:'inherit'});" +
      "console.log(c.pid);setInterval(()=>{},1000)";
    const result = await runProcess({ command: node, args: ["-e", script], cwd: process.cwd(), env: process.env, timeoutMs: 1500 });
    expect(result.error).toContain("timed out");
    const grandchild = Number(result.stdout.trim());
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(() => process.kill(grandchild, 0)).toThrow();
  });
  it("reports a spawn failure instead of throwing", async () => {
    const result = await runProcess({ command: "/nonexistent/bin", args: [], cwd: process.cwd(), env: process.env, timeoutMs: 1000 });
    expect(result.error).toBeDefined();
  });
});
