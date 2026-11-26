#!/usr/bin/env node
// Download a whisper.cpp speech model into Sotto's models folder and verify
// its checksum against the values published by whisper.cpp (models/README.md).
//
//   node scripts/download-model.mjs              # base.en (recommended start)
//   node scripts/download-model.mjs small.en     # better accuracy, slower
//   node scripts/download-model.mjs --list
//
// The models folder is <data dir>/models, the same place the app looks:
//   Linux   ~/.local/share/dev.sotto.desktop/models
//   macOS   ~/Library/Application Support/dev.sotto.desktop/models
//   Windows %APPDATA%\dev.sotto.desktop\models
// Override with SOTTO_DATA_DIR=... or --dir <folder>.
import { createHash } from "node:crypto";
import { createWriteStream, existsSync, mkdirSync, renameSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

// Node's fetch ignores HTTPS_PROXY unless NODE_USE_ENV_PROXY=1 (Node ≥ 22.21);
// re-run with it so the script also works behind corporate proxies.
if ((process.env.HTTPS_PROXY || process.env.https_proxy) && !process.env.NODE_USE_ENV_PROXY) {
  const { spawnSync } = await import("node:child_process");
  const r = spawnSync(process.execPath, process.argv.slice(1), {
    stdio: "inherit",
    env: { ...process.env, NODE_USE_ENV_PROXY: "1" },
  });
  process.exit(r.status ?? 1);
}

const IDENTIFIER = "dev.sotto.desktop";
const BASE_URL = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

// name → [approx size, sha1, note]
const MODELS = {
  "tiny.en": ["75 MB", "c78c86eb1a8faa21b369bcd33207cc90d64ae9df", "fastest, English only"],
  tiny: ["75 MB", "bd577a113a864445d4c299885e0cb97d4ba92b5f", "fastest, multilingual"],
  "base.en": ["142 MB", "137c40403d78fd54d454da0f9bd998f78703390c", "recommended start, English only"],
  base: ["142 MB", "465707469ff3a37a2b9b8d8f89f2f99de7299dac", "recommended start, multilingual"],
  "small.en": ["466 MB", "db8a495a91d927739e50b3fc1cc4c6b8f6c2d022", "more accurate, English only"],
  small: ["466 MB", "55356645c2b361a969dfd0ef2c5a50d530afd8d5", "more accurate, multilingual"],
  "large-v3-turbo-q5_0": ["547 MB", "e050f7970618a659205450ad97eb95a18d69c9ee", "best quality/speed on Apple Silicon or a GPU"],
  "large-v3-turbo": ["1.5 GB", "4af2b29d7ec73d781377bfd1758ca957a807e941", "best quality, needs a fast machine"],
};

function dataDir() {
  if (process.env.SOTTO_DATA_DIR) return process.env.SOTTO_DATA_DIR;
  switch (process.platform) {
    case "darwin":
      return join(homedir(), "Library", "Application Support", IDENTIFIER);
    case "win32":
      return join(process.env.APPDATA ?? join(homedir(), "AppData", "Roaming"), IDENTIFIER);
    default:
      return join(process.env.XDG_DATA_HOME ?? join(homedir(), ".local", "share"), IDENTIFIER);
  }
}

const args = process.argv.slice(2);
if (args.includes("--list") || args.includes("-h") || args.includes("--help")) {
  console.log("Available models:\n");
  for (const [name, [size, , note]] of Object.entries(MODELS)) console.log(`  ${name.padEnd(22)} ${size.padStart(7)}  ${note}`);
  console.log(`\nModels folder: ${join(dataDir(), "models")}`);
  process.exit(0);
}
const dirFlag = args.indexOf("--dir");
const modelsDir = dirFlag >= 0 ? args[dirFlag + 1] : join(dataDir(), "models");
const name = args.find((a, i) => !a.startsWith("--") && (dirFlag < 0 || i !== dirFlag + 1)) ?? "base.en";
const spec = MODELS[name];
if (!spec) {
  console.error(`Unknown model "${name}". Run with --list to see the options.`);
  process.exit(1);
}
const [size, sha1] = spec;
const file = join(modelsDir, `ggml-${name}.bin`);
mkdirSync(modelsDir, { recursive: true });

async function verify(path) {
  const hash = createHash("sha1");
  const { createReadStream } = await import("node:fs");
  await pipeline(createReadStream(path), hash);
  return hash.digest("hex");
}

if (existsSync(file)) {
  process.stdout.write(`ggml-${name}.bin already exists - verifying… `);
  if ((await verify(file)) === sha1) {
    console.log("OK.\n" + file);
    process.exit(0);
  }
  console.log("checksum mismatch, downloading again.");
}

console.log(`Downloading ggml-${name}.bin (${size}) to ${modelsDir}`);
let res;
try {
  res = await fetch(`${BASE_URL}/ggml-${name}.bin`, { redirect: "follow" });
} catch (e) {
  console.error(`Could not reach huggingface.co (${e.cause?.code ?? e.message}). Check your internet connection or proxy.`);
  console.error(`Manual alternative: download ${BASE_URL}/ggml-${name}.bin into ${modelsDir}`);
  process.exit(1);
}
if (!res.ok || !res.body) {
  console.error(`Download failed: HTTP ${res.status} ${res.statusText}`);
  process.exit(1);
}
const total = Number(res.headers.get("content-length") ?? 0);
let done = 0;
let lastPrint = 0;
const hash = createHash("sha1");
const part = `${file}.part`;
const body = Readable.fromWeb(res.body);
body.on("data", (chunk) => {
  hash.update(chunk);
  done += chunk.length;
  const now = Date.now();
  if (process.stdout.isTTY && now - lastPrint > 200) {
    lastPrint = now;
    const pct = total ? ((done / total) * 100).toFixed(1) : "?";
    process.stdout.write(`\r  ${(done / 1e6).toFixed(0)} / ${(total / 1e6).toFixed(0)} MB  (${pct}%)   `);
  }
});
try {
  await pipeline(body, createWriteStream(part));
} catch (e) {
  rmSync(part, { force: true });
  console.error(`\nDownload interrupted: ${e.message}`);
  process.exit(1);
}
const digest = hash.digest("hex");
if (digest !== sha1) {
  rmSync(part, { force: true });
  console.error(`\nChecksum mismatch (expected ${sha1}, got ${digest}). The file was discarded.`);
  process.exit(1);
}
renameSync(part, file);
console.log(`\n✓ Verified (sha1 ${sha1}). ${(statSync(file).size / 1e6).toFixed(0)} MB saved to:\n  ${file}`);
console.log("\nIf Sotto is running, open Settings → Speech model → Reload (or restart the app).");
