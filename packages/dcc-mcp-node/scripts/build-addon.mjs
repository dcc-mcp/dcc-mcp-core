import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const pkgDir = path.dirname(fileURLToPath(import.meta.url));
const addonRoot = path.resolve(pkgDir, "..");
const repoRoot = path.resolve(addonRoot, "..", "..");
const isRelease = process.argv.includes("--release");

function resolveCargoInvocation(extraArgs) {
  if (process.env.CARGO) {
    return { cmd: process.env.CARGO, args: extraArgs };
  }
  try {
    execFileSync("vx", ["--version"], { stdio: "ignore" });
    return { cmd: "vx", args: ["cargo", ...extraArgs] };
  } catch {
    return { cmd: "cargo", args: extraArgs };
  }
}

const metaCall = resolveCargoInvocation(["metadata", "--format-version", "1", "--no-deps"]);
const metaRaw = execFileSync(metaCall.cmd, metaCall.args, {
  cwd: repoRoot,
  encoding: "utf8",
  stdio: ["ignore", "pipe", "inherit"],
});
const targetDir = JSON.parse(metaRaw).target_directory;

const buildArgs = ["build", "-p", "dcc-mcp-node", "--features", "napi-addon"];
if (isRelease) {
  buildArgs.push("--release");
}
const buildCall = resolveCargoInvocation(buildArgs);
execFileSync(buildCall.cmd, buildCall.args, {
  cwd: repoRoot,
  stdio: "inherit",
});

const profileDir = path.join(targetDir, isRelease ? "release" : "debug");
const libFile =
  process.platform === "win32"
    ? "dcc_mcp_node.dll"
    : process.platform === "darwin"
      ? "libdcc_mcp_node.dylib"
      : "libdcc_mcp_node.so";

const src = path.join(profileDir, libFile);
if (!fs.existsSync(src)) {
  throw new Error(`Expected built cdylib at ${src}`);
}

const dst = path.join(addonRoot, "dcc-mcp-node.node");
fs.copyFileSync(src, dst);
console.log(`Staged native addon: ${dst}`);
