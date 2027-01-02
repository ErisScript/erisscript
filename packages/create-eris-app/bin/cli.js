#!/usr/bin/env node
import { mkdirSync, writeFileSync, existsSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";

const args = process.argv.slice(2);
const cmd = args[0] ?? "help";

function scaffold(name) {
  const dir = resolve(name);
  if (existsSync(dir)) {
    console.error(`error: directory already exists: ${dir}`);
    process.exit(1);
  }
  mkdirSync(join(dir, "src"), { recursive: true });
  writeFileSync(
    join(dir, "eris.toml"),
    `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2027"\nentry = "src/main.ers"\n`
  );
  writeFileSync(
    join(dir, "src", "main.ers"),
    `// ErisScript gpui-kit app scaffolded by create-eris-app\nconsole.log("hello from ${name}");\n`
  );
  writeFileSync(
    join(dir, "package.json"),
    JSON.stringify({ name, version: "0.1.0", private: true, type: "module", scripts: { dev: "create-eris-app dev", build: "create-eris-app build" } }, null, 2) + "\n"
  );
  console.log(`Created ErisScript gpui-kit app in ${dir}`);
}

function runEris(erisArgs) {
  const res = spawnSync("eris", erisArgs, { stdio: "inherit" });
  if (res.error) {
    console.error(`error: failed to run 'eris': ${res.error.message}`);
    process.exit(1);
  }
  process.exit(res.status ?? 0);
}

if (cmd === "build") {
  runEris(["build", "--release", "--target", "wasm32"]);
} else if (cmd === "dev") {
  runEris(["run"]);
} else if (cmd === "help" || cmd === "--help" || cmd === "-h") {
  console.log("usage: create-eris-app <project-name|dev|build>");
} else {
  scaffold(cmd);
}
