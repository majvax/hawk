import { describe, expect, test } from "bun:test";

import { csvName, type Program, programsCsv, sortPrograms } from "./inventory.js";

const all: Program[] = [
  { name: "zlib", version: "1.10", from: "pacman", size: 10, needed: true },
  { name: "Firefox", version: "1.9", about: "Browse the web", from: "pacman", size: 300, installed: 1_798_329_600 },
  { name: "notes", version: "2.0", from: "flatpak" },
];
const names = (options: Parameters<typeof sortPrograms>[1]): string[] => sortPrograms(all, options).map((one) => one.name);

describe("installed programs", () => {
  test("are found and put in order", () => {
    expect(names({})).toEqual(["Firefox", "notes", "zlib"]);
    expect(names({ needed: false, descending: true })).toEqual(["notes", "Firefox"]);
    expect(names({ filter: " WEB " })).toEqual(["Firefox"]);
    expect(names({ key: "version" })).toEqual(["Firefox", "zlib", "notes"]);
  });

  test("of an unknown size come last either way", () => {
    expect(names({ key: "size" })).toEqual(["zlib", "Firefox", "notes"]);
    expect(names({ key: "size", descending: true })).toEqual(["Firefox", "zlib", "notes"]);
  });

  test("go to a spreadsheet as text", () => {
    const csv = programsCsv([all[1]!, { name: '=cmd("x")', version: "-1", from: "windows", needed: true }]);
    expect(csv.split("\r\n")).toEqual([
      "Name,Version,About,From,Bytes,Installed,Needed by another",
      "Firefox,1.9,Browse the web,pacman,300,2026-12-27,no",
      `"'=cmd(""x"")",'-1,,windows,,,yes`,
      "",
    ]);
    expect(csvName("Build server / 2")).toBe("Build-server-2-programs.csv");
  });
});
