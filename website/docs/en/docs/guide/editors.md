---
title: Editors
description: VS Code and Zed extensions, and eris lsp diagnostics, hover, go-to-definition, completion, and formatting.
---

# Editors

`eris lsp` is an LSP 3.17 server (stdio). Official VS Code and Zed extensions are included in the repository.

## VS Code

`editors/vscode/` contains TextMate syntax highlighting and an `eris lsp` client.

- Syntax highlighting for ErisScript, C/Wasm FFI types, and JSX UI syntax
- Live parse and type diagnostics via `eris lsp`
- Hover signatures, go-to-definition, context-aware completion (`std:*`, JSX tags/props, symbols)
- Document formatting backed by `eris fmt`

```bash
cd editors/vscode
npm install
# Press F5 in VS Code to launch the Extension Development Host
# To package: npx @vscode/vsce package
```

Settings:

- `eris.serverPath` (default: `"eris"`): path to the `eris` executable
- `eris.serverArgs` (default: `["lsp"]`): arguments passed to the language server

## Zed

The extension in `editors/zed/` is written in ErisScript itself and compiled to a Wasm Component for the `zed:extension` WIT world.

- Tree-sitter syntax highlighting
- `eris lsp` integration (resolves `eris` via `worktree.which("eris")` and spawns `eris lsp`)
- Returns an explanatory error when `eris` is not on `PATH`

```bash
cd editors/zed
ERIS=/path/to/eris bash build.sh
```

In Zed, open Extensions (`zed: extensions`) → **Install Dev Extension** and select `editors/zed`.

## Other editors

Open VSX / Neovim extensions are maintained in [ErisScript/eris-editors](https://github.com/ErisScript/eris-editors).

## Formatting and checking

```bash
eris fmt --write src/*.ers   # format in place
eris fmt --check src/*.ers   # check for differences
eris check src/main.ers      # type-check only
```
