---
title: "std:process"
description: "CLI arguments, environment variables, cwd, exit, PID, subprocesses"
---

# std:process

<ApiModule id="process" version="v1.3.x" />

## Usage

### Arguments, environment, and exit

`args` holds arguments after the program name (`eris run app.ers a b` gives `["a", "b"]`). `env(name)` returns `null` when unset; use `envOr` for a default.

```ers
import { args, cwd, env, envOr, exit, pid } from "std:process";

console.log("args:", args.length);
for (const a of args) {
  console.log(" ", a);
}
console.log("cwd:", cwd());
console.log("pid:", pid());
console.log("home:", envOr("HOME", "(unset)"));
if (env("ERIS_DEMO_EXIT") !== null) {
  exit(2);
}
```

### Run external commands

`spawnSync` captures stdout/stderr as strings. `runSync` inherits stdio and returns only the exit code.

```ers
import { runSync, spawnSync } from "std:process";

const res = spawnSync("echo", ["hello", "from", "child"]);
console.log(res.status);   // 0
console.log(res.stdout);   // hello from child

const code = runSync("true", []);
console.log(code);         // 0
```
