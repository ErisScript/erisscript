---
title: "std:cli"
description: "型安全な CLI ビルダー：オプション、サブコマンド、ヘルプ、シェル補完"
---

# std:cli

<ApiModule id="cli" version="v1.5.x" />

## 使い方

### オプション・サブコマンド・ハンドラ

`Cli` にオプションとサブコマンドを宣言し、`dispatch(args)` でハンドラへ振り分けます。`--help` / `--version` は自動処理されます。`res.value(name)` は未指定なら `null`（デフォルト適用済み）を返します。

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

### ヘルプとシェル補完の生成

`helpText()` / `commandHelpText(name)` は整列された usage を返し、`completions(shell)` は bash / zsh / fish / powershell 用の補完スクリプトを同じ宣言から生成します。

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
