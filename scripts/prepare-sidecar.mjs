import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const args = process.argv.slice(2);
let explicitTarget = null;
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--target" && args[i + 1]) {
    explicitTarget = args[++i];
  }
}

const rustcVerbose = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
const hostLine = rustcVerbose
  .split("\n")
  .find((line) => line.startsWith("host:"));
if (!hostLine) {
  throw new Error("Could not determine host target triple from `rustc -vV`.");
}
const hostTriple = hostLine.slice("host:".length).trim();
const targetTriple = explicitTarget ?? hostTriple;
const isWindowsTarget = targetTriple.includes("windows");
const exeSuffix = isWindowsTarget ? ".exe" : "";

const cargoArgs = ["build", "--release", "-p", "diskexpert-cli"];
if (explicitTarget) {
  cargoArgs.push("--target", explicitTarget);
}

console.log(`Building diskexpert-cli (${targetTriple})...`);
execFileSync("cargo", cargoArgs, { stdio: "inherit" });

const builtBin = explicitTarget
  ? path.join("target", explicitTarget, "release", `diskexpert-cli${exeSuffix}`)
  : path.join("target", "release", `diskexpert-cli${exeSuffix}`);

if (!fs.existsSync(builtBin)) {
  throw new Error(`Expected built CLI binary not found at ${builtBin}`);
}

const outDir = path.join("src-tauri", "binaries");
fs.mkdirSync(outDir, { recursive: true });
const destBin = path.join(outDir, `diskexpert-cli-${targetTriple}${exeSuffix}`);
fs.copyFileSync(builtBin, destBin);
if (!isWindowsTarget) {
  fs.chmodSync(destBin, 0o755);
}

console.log(`Prepared sidecar: ${destBin}`);
