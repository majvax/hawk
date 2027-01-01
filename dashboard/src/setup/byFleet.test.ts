import { expect, test } from "bun:test";
import { looser } from "../recommended.js";
import { asShown, counting, withFleets } from "./byFleet.js";

const own = { "shell.enabled": "false", "shell.system": "true", "files.enabled": "true", "remote.loosen": "auto" };
const all = {
  "shell.enabled": { value: "true", by: "Paris", looser: true },
  "files.enabled": { value: "false", by: "Lyon", looser: false },
};

test("what the fleets say counts, and what that opens is known", () => {
  const now = withFleets(own, all);
  expect(now).toEqual({ ...own, "shell.enabled": "true", "files.enabled": "false" });
  // As System too, which the PC's own settings alone wouldn't show.
  expect(looser(now, {}).map(({ key }) => key)).toEqual(["shell.enabled", "shell.system", "remote.loosen"]);
});

test("a PC that lets nothing be turned on from afar goes by its own, and still closes", () => {
  const strict = { ...own, "remote.loosen": "machine" };
  expect(Object.keys(counting(strict, all))).toEqual(["files.enabled"]);
  expect(withFleets(strict, all)).toEqual({ ...strict, "files.enabled": "false" });
  // Nobody is shown that terminals as System are on then.
  expect(asShown(strict, all)["shell.system"]).toBe("false");
  expect(asShown(own, all)).toBe(own);
});
