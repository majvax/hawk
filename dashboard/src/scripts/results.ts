// What many machines said, made short enough to read: the ones that failed
// first, and machines that said the same thing as one entry.
// app/lib/script_results.dart does the same: change them together.
import type { Result, Sent } from "./runner.js";

// "waiting": its machine is off.
export type Bucket = "failed" | "running" | "waiting" | "done";

export function bucketOf(result: Pick<Result, "phase" | "code">): Bucket {
  switch (result.phase) {
    case "sending":
    case "taken":
    case "waiting":
    case "running":
      return "running";
    case "left":
      return "waiting";
    case "done":
      return result.code === 0 ? "done" : "failed";
    default:
      return "failed";
  }
}

// How it's going, in a few words.
export function outcome(result: Pick<Result, "phase" | "code" | "away"> & Partial<Pick<Result, "until">>): string {
  switch (result.phase) {
    case "left":
      return `Not picked up yet, waits until ${new Date((result.until ?? 0) * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}`;
    case "taken":
      return "The machine has it";
    case "sending":
      return result.away ? "Out of reach, sent once it's back" : "Sending";
    case "waiting":
      return "Waiting for another script";
    case "running":
      return result.away ? "Running, out of reach" : "Running";
    case "done":
      return result.code === 0 ? "Done" : `Exit code ${result.code ?? "unknown"}`;
    case "timed_out":
      return "Out of time";
    case "stopped":
      return "Stopped";
    case "failed":
      return "Didn't start";
    case "interrupted":
      return "Cut off by a restart";
    case "refused":
      return "Not sent";
  }
}

// Colours and cursor moves, which only mean something to a terminal.
const ESCAPES = /\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-_])/g;
const CONTROLS = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g;

// As it would look on paper: a line that was drawn over and over (a
// progress bar) as it was in the end.
export function plain(output: string): string {
  return output
    .replace(ESCAPES, "")
    .replace(/\r+\n/g, "\n")
    .replace(/[^\n]*\r(?=[^\n])/g, "")
    .replace(/\r/g, "")
    .replace(CONTROLS, "");
}

const escapeRegExp = (text: string): string => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

// What's left once the machine's own name, and every number, time, address
// and id, is taken for the same.
export function gist(result: Result): string {
  let text = plain(result.output);
  for (const name of [result.hostname, result.machine]) {
    if (name.length >= 2) text = text.replace(new RegExp(`(?<![\\w-])${escapeRegExp(name)}(?![\\w-])`, "gi"), "@");
  }
  return text
    .replace(/\b(?=[0-9a-f-]*\d)[0-9a-f]{6,}(?:-[0-9a-f]{4,})*\b/gi, "#")
    .replace(/\d+(?:[.,:]\d+)*/g, "#")
    .replace(/[ \t]+/g, " ")
    .trim();
}

export interface Group {
  key: string;
  bucket: Bucket;
  title: string;
  results: Result[];
}

const ORDER: Record<Bucket, number> = { failed: 0, running: 1, waiting: 2, done: 3 };

export function group(results: readonly Result[]): Group[] {
  const groups = new Map<string, Group>();
  for (const result of results) {
    const bucket = bucketOf(result);
    const title = outcome(result);
    // One that's still going says something else every moment.
    const said = bucket === "running" || bucket === "waiting" ? "" : `${result.message ?? ""}\n${result.loaded ? gist(result) : "?"}`;
    const key = `${bucket}\n${title}\n${said}`;
    const found = groups.get(key);
    if (found === undefined) groups.set(key, { key, bucket, title, results: [result] });
    else found.results.push(result);
  }
  for (const { results: members } of groups.values()) members.sort((a, b) => a.machine.localeCompare(b.machine));
  return [...groups.values()].sort((a, b) => ORDER[a.bucket] - ORDER[b.bucket] || b.results.length - a.results.length);
}

export function counts(results: readonly Result[]): Record<Bucket, number> {
  const count = { failed: 0, running: 0, waiting: 0, done: 0 };
  for (const result of results) count[bucketOf(result)] += 1;
  return count;
}

export function summary(results: readonly Result[]): string {
  const count = counts(results);
  const parts = (["failed", "running", "waiting", "done"] as const).map((bucket) => count[bucket] > 0 && `${count[bucket]} ${bucket}`);
  return parts.filter(Boolean).join(", ") || "Not sent to any machine";
}

// The end of it, where an error usually is.
export function lastLines(output: string, count: number): { lines: string[]; more: number } {
  const lines = plain(output).trimEnd().split("\n");
  if (lines.length === 1 && lines[0] === "") return { lines: [], more: 0 };
  return { lines: lines.slice(-count), more: Math.max(0, lines.length - count) };
}

// The lines that have `text` in them.
export function matching(output: string, text: string): string[] {
  const wanted = text.trim().toLowerCase();
  if (wanted === "") return [];
  return plain(output)
    .split("\n")
    .filter((line) => line.toLowerCase().includes(wanted));
}

// Those with `text` in their name, how they went, or their output.
export function search(results: readonly Result[], text: string): Result[] {
  const wanted = text.trim().toLowerCase();
  if (wanted === "") return [...results];
  return results.filter((result) =>
    [result.machine, result.hostname, outcome(result), result.message ?? "", plain(result.output)].some((said) =>
      said.toLowerCase().includes(wanted),
    ),
  );
}

// All of it as one file.
export function report(sent: Sent): string {
  const heading = `${sent.name}, ${new Date(sent.at).toLocaleString()}\n${summary(sent.results)}\n`;
  const parts = group(sent.results).flatMap(({ results }) =>
    results.map((result) => {
      const output = plain(result.output).trimEnd();
      const said = [
        result.message,
        result.cut ? "(the start of the output wasn't kept)" : null,
        !result.loaded ? "(the output is still on the machine)" : output === "" ? "(no output)" : output,
      ];
      return `=== ${result.machine}: ${outcome(result)} ===\n${said.filter((line) => line !== null).join("\n")}\n`;
    }),
  );
  return [heading, ...parts].join("\n");
}

// What to call a script that wasn't given a name: its first line that isn't
// a comment.
export function nameOf(script: string): string {
  const line = script
    .split("\n")
    .map((candidate) => candidate.trim())
    .find((candidate) => candidate !== "" && !/^(#|::|rem\b|@echo off|set -)/i.test(candidate));
  return (line ?? "Script").slice(0, 60);
}
