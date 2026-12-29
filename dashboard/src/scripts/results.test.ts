import { describe, expect, test } from "bun:test";

import { bucketOf, gist, group, lastLines, matching, nameOf, plain, report, search, summary } from "./results.js";
import type { Result, Sent } from "./runner.js";

const result = (machine: string, output: string, overrides: Partial<Result> = {}): Result => ({
  machineId: machine,
  machine,
  hostname: machine,
  phase: "done",
  away: false,
  code: 0,
  message: null,
  started: 1,
  ended: 2,
  output,
  cut: false,
  loaded: true,
  ...overrides,
});

describe("results", () => {
  test("the same output is one entry, and what failed goes first", () => {
    const groups = group([
      result("web-1", "Updated web-1 in 3.2s\n"),
      result("db", "tar: /srv: no space left on device\n", { code: 2 }),
      result("web-2", "Updated web-2 in 14.75s\n"),
      result("nas", "still going 41%", { phase: "running", code: null }),
      result("web-3", "Updated WEB-3 in 9s\n"),
      result("mail", "permission denied\n", { code: 2 }),
      result("old", "", { phase: "refused", code: null, message: "too old" }),
    ]);
    expect(groups.map(({ bucket, title, results }) => [bucket, title, results.map(({ machine }) => machine)])).toEqual([
      ["failed", "Exit code 2", ["db"]],
      ["failed", "Exit code 2", ["mail"]],
      ["failed", "Not sent", ["old"]],
      ["running", "Running", ["nas"]],
      ["done", "Done", ["web-1", "web-2", "web-3"]],
    ]);
  });

  test("times, addresses and ids don't tell two apart, and words do", () => {
    const said = (output: string) => gist(result("pc", output));
    expect(said("12:04:31 commit 9f1c2ab3 on 10.0.0.4")).toBe(said("08:59:02 commit 77aa01de on 192.168.1.20"));
    expect(said("3 packages updated")).not.toBe(said("3 packages failed"));
    // The machine's name inside another word is that word.
    expect(said("pcre is installed")).toBe("pcre is installed");
    expect(said("a facade")).toBe("a facade");
  });

  test("what's meant for a terminal is left out", () => {
    expect(plain("\x1b[1;31merror\x1b[0m: no\r\n")).toBe("error: no\n");
    expect(plain("10%\r50%\r100%\ndone")).toBe("100%\ndone");
    expect(plain("\x1b]0;title\x07text\x07")).toBe("text");
  });

  test("the last lines, and those searched for", () => {
    const output = "one\ntwo\nthree\nfour\n\n";
    expect(lastLines(output, 2)).toEqual({ lines: ["three", "four"], more: 2 });
    expect(lastLines("\n", 2)).toEqual({ lines: [], more: 0 });
    expect(matching(output, "T")).toEqual(["two", "three"]);
    const both = [result("a", "disk full"), result("b", "fine")];
    expect(search(both, "FULL").map(({ machine }) => machine)).toEqual(["a"]);
    expect(search(both, " ")).toHaveLength(2);
  });

  test("a report has every machine, whatever came of it", () => {
    const results = [result("a", "fine\n"), result("b", "", { phase: "timed_out", code: null }), result("c", "x", { cut: true })];
    const sent: Sent = { id: "1", name: "Try", language: "shell", minutes: 1, account: "user", at: 0, script: "", mine: true, schedule: null, rest: [], results };
    const text = report(sent);
    expect(text).toContain("1 failed, 2 done");
    expect(text).toContain("=== b: Out of time ===\n(no output)");
    expect(text).toContain("=== a: Done ===\nfine\n");
    expect(text.indexOf("=== b")).toBeLessThan(text.indexOf("=== a"));
    expect(summary([])).toBe("Not sent to any machine");
    expect(bucketOf(result("d", "", { code: null }))).toBe("failed");
  });

  test("a script is called after what it does", () => {
    expect(nameOf("#!/bin/bash\n# updates\nset -e\n\n  apt upgrade -y\n")).toBe("apt upgrade -y");
    expect(nameOf("@echo off\r\nREM hello\r\nipconfig")).toBe("ipconfig");
    expect(nameOf("# nothing\n")).toBe("Script");
  });
});
