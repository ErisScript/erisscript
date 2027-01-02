<div align="center">
  <a href="https://eris-script.pages.dev/">
    <img src="docs/images/erisscript-icon.png" alt="ErisScript" width="112" />
    <h2>ErisScript</h2>
  </a>

  English | [日本語](README.md)
</div>

- 🧩 JavaScript syntax as-is, with JSX support
- 📏 Static typing with no `any` or `unknown`
- ∅ No `undefined`; `null` is handled safely
- 🔀 Package publishing as well as importing C and Wasm
- 📦 Compiles to WebAssembly as well as native binaries
- ♻️ Fully self-hosted in ErisScript
- ⚡ Fast with no overhead, faster than Node.js / Deno / Bun

### **Good fit for**

- Developers who want TypeScript-style type safety while shipping **native binaries**
- Developers lowering the cost of moving toward C / Rust while keeping **JavaScript ergonomics**
- Games, tools, CLI apps, and embedded targets where predictable performance and **small binaries** matter

### **Not a fit for**

- Projects that rely on dynamic runtime **flexibility**
- Projects that want to use the **npm ecosystem** as-is

## Installation

All-in-One packages are available from [GitHub Releases](https://github.com/ErisScript/erisscript/releases).

> [!WARNING]
> Linux 32bit is likely unsupported.

| Platform | Method |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe` (no admin required, installs to `AppData\Local`) |
| Linux (x64) | `curl` + `sh` below |
| macOS (arm64 / x64) | `curl` + `sh` below |
| Android (Termux) | `curl` + `sh` below (runtime + `std` bundles for arm64 / x64 / x86) |

```sh
curl -fsSL https://github.com/ErisScript/erisscript/releases/download/v1.5.1/install.sh | sh
```

To pin a version, pass `--version` (`ERIS_VERSION=v1.5.1` also works).

```sh
curl -fsSL https://github.com/ErisScript/erisscript/releases/download/v1.5.2/install.sh | sh -s -- --version v1.5.2
```

Extracting the archive and running `./install.sh` also works.

The installer verifies the downloaded archive against the release's `SHA256SUMS` before installing.

> [!NOTE]
> You can update with `eris update @latest`.

Linux (x64) requirement: glibc 2.34 or newer (Ubuntu 22.04 / Debian 12 / RHEL 9 or later, or an equivalent distribution). The LLVM libraries the compiler uses, including their dependencies (libedit / libtinfo and friends), are all bundled in the package, so there is nothing extra to install.

`eris check` caches the module dependency graph together with separate content and public-API fingerprints (supporting re-exports, circular imports, additions, and deletions) and replays exact diagnostics and exit codes when unchanged. Use `--explain` (or `ERIS_CHECK_EXPLAIN=1`) to inspect why each file was rechecked, or `ERIS_NO_CACHE=1` to bypass caching. `eris test` skips only previously passed pure tests whose transitive dependencies are unchanged (always re-running failed tests and tests that may depend on time, randomness, environment variables, filesystem, networking, FFI, or `unsafe`) and reports the skipped count.

C headers can be imported directly via relative paths such as `import { foo } from "./c_dir/main.h";` (same-directory `#include` directives are resolved automatically; `c:...` remains supported, and linking the C implementation via `.c` / `.a` / `--link` is still configured separately). See [docs/error-handling.en.md](docs/error-handling.en.md) for `class` / `struct` / `interface` / `type` roles, `const` value-struct rules (direct field writes on a `const` `struct` are rejected — use `let` locally or `class` for shared mutable state), and error-handling boundaries.

---

## About Benchmarks

Current code generation quality on small microbenchmarks is published in [BENCH.md](BENCH.md).

> [!CAUTION]
> **This is not a claim that we beat Rust or C on every workload.**  
> In particular, the `fib` number does not mean "function calls are many times faster"; it is the result of 1-level inlining of pure self-recursion combined with LLVM CSE rewriting the recurrence. See BENCH for details.

## Editor Support

- **VS Code** (`editors/vscode/`): TextMate syntax highlighting / LSP
- **Zed** (`editors/zed/`): Tree-sitter syntax highlighting / LSP

---

## Contributors / Special Thanks

<!-- CONTRIBUTORS:START -->
<p>
  <a href="https://about.last2014.com"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/last2014-en-dark.svg" /><img src="docs/images/contributors/last2014-en-light.svg" width="380" alt="Last2014 (@last2014) — Add Feat &amp; Enhance &amp; Bug Fix" /></picture></a>
  <a href="https://github.com/sofia-gros"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/gh-sofia-gros-en-dark.svg" /><img src="docs/images/contributors/gh-sofia-gros-en-light.svg" width="380" alt="sofia-gros (@sofia-gros) — Creator &amp; Maintainer" /></picture></a>
</p>
<!-- CONTRIBUTORS:END -->

<sub>GitHub contributors are synced automatically via GitHub Actions. Non-GitHub contributors (Misskey / Forgejo, etc.) are registered in <a href="contributors.json"><code>contributors.json</code></a> and rendered in the same card format.</sub>

## Sponsors

<!-- SPONSORS:START -->
<p>
  <a href="https://github.com/alexfrih"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/sponsors/gh-alexfrih-en-dark.svg" /><img src="docs/images/sponsors/gh-alexfrih-en-light.svg" width="380" alt="Alexandre FRIH (@alexfrih) — Sponsor (Buy Me a Coffee)" /></picture></a>
</p>
<!-- SPONSORS:END -->

<sub>Sponsors are managed in <a href="sponsors.json"><code>sponsors.json</code></a>. When a GitHub link is provided, GitHub Actions automatically fetches the profile and renders the sponsor card in the same format as contributors.</sub>

## License

> [!WARNING]
> Contributor and sponsor images under `docs/images/contributors/` and `docs/images/sponsors/` belong to their respective rights holders.

- **Source code and documentation**: [Apache License, Version 2.0](LICENSE)
- **ErisScript official image assets** (`docs/images/erisscript-icon.svg`, `docs/images/erisscript-icon.png`, `docs/images/wgpu_ui_demo.png`): [MIT License](docs/images/LICENSE) (MIT license is also noted in the header / metadata of each image file)

<div align="center">
  <a href="https://buymeacoffee.com/sofiagros">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/sponsors/buymeacoffee-en-dark.svg" />
      <img src="docs/images/sponsors/buymeacoffee-en-light.svg" width="760" alt="Become a Sponsor — Support ErisScript on Buy Me a Coffee" />
    </picture>
  </a>
</div>
