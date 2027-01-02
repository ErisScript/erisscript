import { readFileSync } from "node:fs";

export async function loadGpuiKitWasm(wasmPath, imports = {}) {
  const bytes = readFileSync(wasmPath);
  const mod = await WebAssembly.compile(bytes);
  const inst = await WebAssembly.instantiate(mod, imports);
  return {
    module: mod,
    instance: inst,
    exports: inst.exports,
  };
}

export function defineApp(config) {
  if (!config || typeof config.name !== "string") {
    throw new Error("defineApp requires { name: string, entry?: string }");
  }
  return {
    name: config.name,
    entry: config.entry ?? "src/main.ers",
    target: config.target ?? "wasm32",
    ui: "eris-gpui-kit",
  };
}
