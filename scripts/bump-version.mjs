import { execFileSync } from "node:child_process";
import fs from "node:fs";

const args = process.argv.slice(2);
const shouldTag = args.includes("--tag");
const shouldPush = args.includes("--push");
const bumpArg = args.find((a) => !a.startsWith("--"));

if (!bumpArg) {
  console.error("Usage: node scripts/bump-version.mjs <X.Y.Z|patch|minor|major> [--tag] [--push]");
  process.exit(1);
}

const pkgPath = "package.json";
const tauriConfPath = "src-tauri/tauri.conf.json";
const cargoPath = "Cargo.toml";

const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
const currentVersion = pkg.version;

function nextVersion(current, spec) {
  const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(current);
  if (!m) {
    throw new Error(`Current version '${current}' is not strict semver X.Y.Z.`);
  }
  let [major, minor, patch] = m.slice(1).map(Number);
  if (spec === "patch") {
    patch += 1;
  } else if (spec === "minor") {
    minor += 1;
    patch = 0;
  } else if (spec === "major") {
    major += 1;
    minor = 0;
    patch = 0;
  } else if (/^\d+\.\d+\.\d+$/.test(spec)) {
    return spec;
  } else {
    throw new Error(`Invalid version spec '${spec}'. Use X.Y.Z, patch, minor, or major.`);
  }
  return `${major}.${minor}.${patch}`;
}

const targetVersion = nextVersion(currentVersion, bumpArg);

// 1. Update package.json
pkg.version = targetVersion;
fs.writeFileSync(pkgPath, `${JSON.stringify(pkg, null, 2)}\n`);

// 2. Update src-tauri/tauri.conf.json
const tauriConf = JSON.parse(fs.readFileSync(tauriConfPath, "utf8"));
tauriConf.version = targetVersion;
fs.writeFileSync(tauriConfPath, `${JSON.stringify(tauriConf, null, 2)}\n`);

// 3. Update [workspace.package] version in Cargo.toml
const cargoToml = fs.readFileSync(cargoPath, "utf8");
const updatedCargo = cargoToml.replace(
  /(\[workspace\.package\][\s\S]*?^version\s*=\s*")([^"]+)(")/m,
  `$1${targetVersion}$3`
);
if (updatedCargo === cargoToml && !cargoToml.includes(`version = "${targetVersion}"`)) {
  throw new Error("Could not find [workspace.package] version field in Cargo.toml.");
}
fs.writeFileSync(cargoPath, updatedCargo);

console.log(`Updated version: ${currentVersion} -> ${targetVersion}`);
console.log(`  - ${pkgPath}`);
console.log(`  - ${tauriConfPath}`);
console.log(`  - ${cargoPath}`);

if (shouldTag || shouldPush) {
  const tag = `v${targetVersion}`;
  execFileSync("git", ["add", pkgPath, tauriConfPath, cargoPath], { stdio: "inherit" });
  execFileSync("git", ["commit", "-m", `Release ${tag}`], { stdio: "inherit" });
  execFileSync("git", ["tag", "-a", tag, "-m", `Release ${tag}`], { stdio: "inherit" });
  console.log(`Committed and tagged ${tag}`);

  if (shouldPush) {
    execFileSync("git", ["push", "origin", "main", tag], { stdio: "inherit" });
    console.log(`Pushed main and ${tag} to origin`);
  }
}
