---
title: "std:cli"
description: "Type-safe CLI builder: options, subcommands, help, shell completions"
---

# std:cli

<ApiModule id="cli" version="v1.4.x" />

## Usage

### Options, subcommands, and handlers

Declare options and subcommands on `Cli`, then route with `dispatch(args)`. `--help` / `--version` are handled automatically. `res.value(name)` returns `null` when absent (defaults already applied).

```ers
import { Cli, ParseResult, flagOption, valueOption } from "std:cli";
import { args, exit } from "std:process";

const cli = new Cli("greet", "Greet a user.");
cli.setVersion("1.0.0");
cli.option(flagOption("verbose", "v", "Verbose output"));

const build = cli.command("build", "Build the project");
build.option(flagOption("release", "r", "Release build"));
build.option(valueOption("output", "o", "Output file", "FILE"));

cli.on("build", (res: ParseResult): int => {
  const out = res.value("output") ?? "dist/app";
  console.log("building", out, "release=" + res.flag("release"));
  return 0;
});

exit(cli.dispatch(args));
```

### Help text and shell completions

`helpText()` / `commandHelpText(name)` render aligned usage text; `completions(shell)` generates bash / zsh / fish / powershell scripts from the same declarations.

```ers
import { Cli, flagOption, valueOption } from "std:cli";

const cli = new Cli("mytool", "Example tool.");
cli.option(valueOption("config", "c", "Config file", "PATH"));
cli.option(flagOption("verbose", "v", "Verbose output"));
cli.command("run", "Run the tool");

console.log(cli.helpText());
console.log(cli.commandHelpText("run"));

// Generate a completion script from the same declarations:
console.log(cli.completions("bash").slice(0, 80));
console.log(cli.completions("zsh").includes("#compdef mytool")); // true
```
