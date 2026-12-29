# ErisScript for Visual Studio Code

Syntax highlighting and LSP support (`eris lsp`) for ErisScript (`.ers`) files.

## Features

- Syntax highlighting for ErisScript, C/Wasm FFI types, and JSX UI syntax
- Live parse & type diagnostics via `eris lsp`
- Hover signatures, go-to-definition, context-aware completion (`std:*`, JSX tags/props, symbols)
- Document formatting backed by `eris fmt`

## Setup

1. Ensure the `eris` binary is on your `PATH` (or configure `eris.serverPath` in VS Code settings).
2. Install dependencies:
   ```bash
   cd editors/vscode
   npm install
   ```
3. Press `F5` in VS Code to launch an Extension Development Host, or package with `npx @vscode/vsce package`.

## Settings

- `eris.serverPath` (default: `"eris"`): path to the `eris` executable.
- `eris.serverArgs` (default: `["lsp"]`): arguments passed to the language server.
