# ErisScript for Zed

Zed editor extension for ErisScript (`.ers`), with its Wasm module implemented in ErisScript (`src/lib.ers`).

## Layout

- `extension.toml` — Zed extension manifest registering the `eris-lsp` language server
- `languages/erisscript/config.toml` — language settings and `.ers` association
- `languages/erisscript/highlights.scm` — syntax highlight queries
- `src/lib.ers` — ErisScript Wasm extension entrypoint
- `build.sh` — compiles `src/lib.ers` to `extension.wasm` via `eris build --target wasm32 --release`

## Build & Install

```bash
cd editors/zed
./build.sh
```

Then in Zed:
1. Open Extensions (`zed: extensions`).
2. Click **Install Dev Extension** and select `editors/zed`.
3. Ensure `eris` is on your `PATH` so `eris lsp` can start automatically when opening `.ers` files.

## Known limitation

The extension Wasm is currently a core Wasm module, not a Wasm Component, so Zed cannot load it (`extension erisscript has no zed:api-version section`).  
The language definition (file association and syntax highlighting) works, but the `eris-lsp` integration is **not active** until Wasm Component Model (WIT) output is implemented — see `docs/ROADMAP_GROUP.md` item #18 (planned for v1.8.0).
