# `create-eris-app` (Node.js + Wasm bridge for `eris gpui-kit`)

Experimental npm package allowing JavaScript/Node.js developers to scaffold and build standalone apps using **eris gpui-kit** compiled to Wasm.

## Usage

```bash
npx create-eris-app my-app
cd my-app
npm run dev
npm run build
```

## Architecture

- UI layer: `eris gpui-kit` compiled with `eris build --target wasm32 --release`.
- Host bridge: `loadGpuiKitWasm(wasmPath, imports)` in `src/index.js`.
- CLI: wraps `eris run` / `eris build --target wasm32 --release`.
