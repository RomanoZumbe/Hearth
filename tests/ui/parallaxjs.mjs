// "parallaxjs": the pure helpers of the Parallax plugin's modules (no server, no browser):
// head tracking, gestures, the wave waterfall and the scenes, one file each. Prints their
// PASS/FAIL lines and the summed failures for run.sh.
import { execFileSync } from "node:child_process";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
let failures = 0;
for (const t of ["track", "hands", "wave", "scenes"]) {
  let out = "";
  try { out = execFileSync(process.execPath, [`${here}/parallax-${t}.mjs`], { encoding: "utf8" }); } catch (e) { out = `${e.stdout || ""}${e.stderr || ""}`; }
  const last = out.trim().split("\n").reverse().find((l) => l.startsWith("{"));
  const n = last ? JSON.parse(last).failures : 1;
  failures += n;
  console.log(n === 0 ? "PASS" : "FAIL", `parallax-${t}: ${out.trim().split("\n").filter((l) => /passed/.test(l)).pop() || "no result"}`);
}
console.log(JSON.stringify({ failures }));
