<div align="center">
  <a href="https://eris-script.pages.dev/">
    <img src="docs/images/erisscript-icon.png" alt="ErisScript" width="112" />
    <h2>ErisScript</h2>
  </a>

  [English](readme_en.md) | 日本語
</div>

- 🧩 構文はJavaScriptそのまま JSXにも対応
- 📏 静的型付けで`any`・`unknown`はなし
- ∅ `undefined`なしで`null`は安全に
- 🔀 パッケージ公開はもちろんCやWasmのインポートも可能
- 📦 ネイティブバイナリの他にWebAssemblyへのコンパイルも
- ♻️ ErisScriptによる完全セルフホスト
- ⚡ 高速でオーバーヘッドなし Node.js・Deno・Bunより高速

### 向いている人

- TypeScript の型安全性は欲しいが、最終成果物として**ネイティブバイナリが必要**な人
- C / Rust への移行コストを下げたいが、**JavaScriptの書き味**を残したい人
- ゲーム・ツール・CLI・埋め込みなどで、予測可能な性能と**小さなバイナリ**が欲しい人

### 向いていない人

- ランタイムの**柔軟性**を重視する人
- **npmによるエコシステム**をそのまま使いたい人

## インストール

[GitHub Releases](https://github.com/ErisScript/erisscript/releases)から全部入りをダウンロードできます。

> [!WARNING]
> Linux 32bitは恐らくサポート対象外です。

| プラットフォーム | 方法 |
| --- | --- |
| Windows (x64) | `erisscript-windows-x64-setup.exe`（管理者権限不要・`AppData\Local`にインストール） |
| Linux (x64) | 下記の `curl` + `sh` |
| macOS (arm64 / x64) | 下記の `curl` + `sh` |
| Android (Termux) | 下記の `curl` + `sh`（arm64・x64・x86向けにランタイムと標準ライブラリを配布中） |

```sh
curl -fsSL https://github.com/ErisScript/erisscript/releases/download/v1.5.1/install.sh | sh
```

バージョンを固定する場合は `--version` を渡します（`ERIS_VERSION=v1.5.1` でも指定可能です）。

```sh
curl -fsSL https://github.com/ErisScript/erisscript/releases/download/v1.5.2/install.sh | sh -s -- --version v1.5.2
```

アーカイブを展開して `./install.sh` を実行する方法も利用できます。

インストーラは、ダウンロードしたアーカイブをリリースの `SHA256SUMS` と照合してからインストールします。

> [!NOTE]
> アップデートは`eris update @latest`で可能です。

Linux (x64) の動作要件: glibc 2.34 以上（Ubuntu 22.04 / Debian 12 / RHEL 9 以降、または同等のディストリビューション）。コンパイラが使う LLVM とその依存ライブラリ（libedit / libtinfo など）はすべてパッケージに同梱されているため、別途インストールは不要です。

`eris check` はモジュール依存グラフと公開 API 指紋（`contentHash` / `apiHash`、循環 import・再 export・ファイル追加/削除対応）をキャッシュし、変更なし時は診断・終了コードをそのまま再生します。`--explain`（または `ERIS_CHECK_EXPLAIN=1`）で再チェック対象と理由を表示でき、`ERIS_NO_CACHE=1` でキャッシュを無効化できます。`eris test` は依存が変わらない成功済みの純粋テストのみを省略し（失敗テストや時刻・乱数・環境変数・ファイル・通信・FFI・`unsafe` に依存するテストは必ず再実行）、省略件数を表示します。

C ヘッダは `import { foo } from "./c_dir/main.h";` のように相対パスで直接 import できます（同ディレクトリ内の `#include` を自動解決。既存の `c:...` も利用可。C 実装の `.c` / `.a` / `--link` 指定は引き続き別途必要）。型定義・可変性・エラー境界の詳細は [docs/error-handling.md](docs/error-handling.md) を参照してください（`const` 束縛された値型 `struct` の直接フィールド書き換えはコンパイルエラー。変更するなら `let`、共有参照なら `class`）。

---

## ベンチマークについて

小さなマイクロベンチマークにおける現時点のコード生成品質を[BENCH_ja.md](BENCH_ja.md)で公開しています。

> [!CAUTION]
> __*あらゆるワークロードでRustやCを上回る*という主張ではありません__  
> 特に`fib`の数値は「関数呼び出しが何倍も速い」のではなく、純粋自己再帰の 1 段インライン化と LLVM CSE による漸化式変換の効果です。詳細は BENCH を参照してください。

## エディタサポート

- **VS Code** (`editors/vscode/`): TextMate構文ハイライト / LSP
- **Zed** (`editors/zed/`): Tree-sitter構文ハイライト / LSP

---

## コントリビュータ / Special Thanks

<!-- CONTRIBUTORS:START -->
<p>
  <a href="https://about.last2014.com"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/last2014-ja-dark.svg" /><img src="docs/images/contributors/last2014-ja-light.svg" width="380" alt="Last2014 (@last2014) — 機能追加・改善・バグ修正" /></picture></a>
  <a href="https://github.com/sofia-gros"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/contributors/gh-sofia-gros-ja-dark.svg" /><img src="docs/images/contributors/gh-sofia-gros-ja-light.svg" width="380" alt="sofia-gros (@sofia-gros) — ErisScript 開発者・メンテナー" /></picture></a>
</p>
<!-- CONTRIBUTORS:END -->

## スポンサー / Sponsors

<!-- SPONSORS:START -->
<p>
  <a href="https://github.com/alexfrih"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/sponsors/gh-alexfrih-ja-dark.svg" /><img src="docs/images/sponsors/gh-alexfrih-ja-light.svg" width="380" alt="Alexandre FRIH (@alexfrih) — スポンサー（Buy Me a Coffee）" /></picture></a>
</p>
<!-- SPONSORS:END -->

<sub>スポンサー情報は <a href="sponsors.json"><code>sponsors.json</code></a> で管理しており、GitHub リンクがある場合は GitHub Actions でカード画像を自動生成します。</sub>

## ライセンス

> [!WARNING]
> `docs/images/contributors/`・`docs/images/sponsors/`配下のコントリビュータ／スポンサー画像はそれぞれの権利者に帰属します。

- **ソースコード・ドキュメント**: [Apache License, Version 2.0](LICENSE)
- **ErisScript 公式画像アセット**（`docs/images/erisscript-icon.svg`, `docs/images/erisscript-icon.png`, `docs/images/wgpu_ui_demo.png`）: [MIT License](docs/images/LICENSE)（各画像ファイル内のヘッダ／メタデータにも MIT ライセンスを記載しています）

<div align="center">
  <a href="https://buymeacoffee.com/sofiagros">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="docs/images/sponsors/buymeacoffee-ja-dark.svg" />
      <img src="docs/images/sponsors/buymeacoffee-ja-light.svg" width="760" alt="スポンサー募集中 — Buy Me a Coffee で ErisScript を支援" />
    </picture>
  </a>
</div>
