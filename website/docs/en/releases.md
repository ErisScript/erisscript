---
title: "Release notes"
description: "Official ErisScript release notes, generated automatically from CHANGELOG.md in the repository."
outline: [2, 2]
---

# Release notes

Generated automatically from [CHANGELOG.md](https://github.com/ErisScript/erisscript/blob/dev/CHANGELOG.md) in the repository. The latest version is **v1.4.3**. Entry text follows the repository changelog (Japanese).

## v1.4.3 <Badge type="latest" text="Latest" />

### General

- <Badge type="feat" text="Feat" /> wasm32 でデスクトップ/Web 共通メインループ用のライブラリフック `eris_web_frame` をエクスポート

[View all changes from v1.4.2 to v1.4.3 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.4.2...v1.4.3)

## v1.4.2

### General

- <Badge type="feat" text="Feat" /> wasm32 のフリースタンディングランタイムと VFS を完成
- <Badge type="fix" text="Fix" /> wasm32 の memcpy/memset における size_t の扱いを修正
- <Badge type="fix" text="Fix" /> Windows のスタンドアロンエントリシムに exit と PE TLS ディレクトリを追加
- <Badge type="examples" text="Examples" /> wgpu_ui_app を同梱の eris-wgpu に移植し、カスタム C ブリッジを廃止。引数なしで実行すると対話ウィンドウを開くようにし、uint8→int の戻り値を修正
- <Badge type="docs" text="Docs" /> ErisScript の画像アセットを MIT ライセンスとし、ライセンスメタデータを埋め込み

[View all changes from v1.4.1 to v1.4.2 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.4.1...v1.4.2)

## v1.4.1

### General

- <Badge type="change" text="Chg" /> Misskey 関連要素を削除（misskey.systems への負荷を削減）
- <Badge type="dev" text="Dev" /> update_contributors.mjs を ErisScript でリライト
- <Badge type="docs" text="Docs" /> ロードマップ #18 を v1.4.0 リリースに伴い完了として記録

[View all changes from v1.4.0 to v1.4.1 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.4.0...v1.4.1)

## v1.4.0

### General

- <Badge type="feat" text="Feat" /> Wasm Component Model（WIT）と wasm32-wasip2 をサポート
- <Badge type="feat" text="Feat" /> コントリビューター＆ Special Thanks カードの自動生成（Misskey 対応）
- <Badge type="fix" text="Fix" /> v1.2.1 の CI ブートストラップ互換のため `string.lastIndexOf` の使用を回避

### Tools

- <Badge type="fix" text="Fix" /> Zed 拡張機能でシンタックスハイライトが効くように修正

### Docs

- <Badge type="docs" text="Docs" /> ErisScript Organization の60項目ロードマップを追加
- <Badge type="docs" text="Docs" /> README（日英）・BENCH・ビルド/パッケージ文書を改訂し、examples/ へのリンクを追加
- <Badge type="docs" text="Docs" /> マージ方法を追記

[View all changes from v1.3.3 to v1.4.0 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.3.3...v1.4.0)

## v1.3.3

### General

- <Badge type="feat" text="Add" /> プロジェクトに Apache License 2.0 を追加
- <Badge type="docs" text="Docs" /> structs ベンチマーク結果を更新

### Compiler

- <Badge type="feat" text="Feat" /> export-from による再エクスポート、非リテラルフィールドの型推論、クラスのクロージャフィールドをサポート
- <Badge type="perf" text="Perf" /> PlaceLoad/PlaceStore に配列要素の TBAA メタデータを付与

### Tools

- <Badge type="feat" text="Feat" /> `eris test` ランナーを追加。LSP でマニフェストの `include_dirs` に対応
- <Badge type="fix" text="Fix" /> パッケージのカスタムインストールディレクトリ検出（#3）、絶対パス依存、推移的な `[build]` フラグを修正

[View all changes from v1.3.2 to v1.3.3 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.3.2...v1.3.3)

## v1.3.2

### General

- <Badge type="fix" text="Fix" /> 同梱の std/include/runtime の自動解決と、`eris install` での推移的依存の解決
- <Badge type="dev" text="Dev" /> バイリンガルの Issue フォームと PR テンプレートを追加
- <Badge type="docs" text="Docs" /> fib のアセンブリ監査、公平なワークロードへの調整、ばらつきを含む v1.3 のメトリクスで BENCH を更新

### Compiler

- <Badge type="fix" text="Fix" /> exprSpanTypes をスパン全体でキー化し、実装者0件のインターフェースディスパッチを許可

[View all changes from v1.3.1 to v1.3.2 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.3.1...v1.3.2)

## v1.3.1

### General

- <Badge type="fix" text="Fix" /> Windows の libxml2 用に ICU DLL を同梱

[View all changes from v1.3.0 to v1.3.1 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.3.0...v1.3.1)

## v1.3.0

### General

- <Badge type="perf" text="Perf" /> ベンチマーク 6/6 で Rust を上回る
- <Badge type="fix" text="Fix" /> Linux のメモリリークを修正
- <Badge type="feat" text="Feat" /> wgpu-native デモを追加

### Standard library

- <Badge type="change" text="Chg" /> std を完全 ErisScript 化（zero-Rust）

### Tools

- <Badge type="feat" text="Feat" /> パッケージレジストリと `eris install` / `eris update` / config CLI を追加

[View all changes from v1.2.1 to v1.3.0 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.2.1...v1.3.0)

## v1.2.1

### General

- <Badge type="feat" text="Feat" /> `Error.stack` を追加
- <Badge type="feat" text="Feat" /> コンパイラに `--lang` フラグを追加
- <Badge type="ci" text="CI" /> CI を近代化し、macos-arm64 のクロスコンパイルを追加

### Standard library

- <Badge type="fix" text="Fix" /> std:fs を修正
- <Badge type="test" text="Test" /> std:sqlite のテストと v1.2.0 の回帰テストを追加

### Tools

- <Badge type="feat" text="Feat" /> パッケージの Git 依存と resolveBare に対応

[View all changes from v1.2.0 to v1.2.1 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.2.0...v1.2.1)

## v1.2.0

### General

- <Badge type="ci" text="CI" /> macOS のブートストラップを `--emit-ir` + clang 方式に変更し、CI ブートストラップを堅牢化

### Compiler

- <Badge type="perf" text="Perf" /> 借用推論（Rule D）、クラスエスケープ時のスタック割り当て（Rule E）、LLVM noalias、高速な str アロケーション、wasm-opt を導入
- <Badge type="feat" text="Feat" /> SSO（不滅の空文字列/ASCII-1 + TLS プール）、増分サイクル GC、C ヘッダ前処理の並列化

### Standard library

- <Badge type="feat" text="Feat" /> std:bytes / std:crypto / std:sync / std:ui / std:wasm / std:net / std:http / std:sqlite を追加
- <Badge type="fix" text="Fix" /> ジェネリッククラスの単相化を修正
- <Badge type="fix" text="Fix" /> Windows で std:crypto / std:net 用に bcrypt と ws2_32 をリンク

### Tools

- <Badge type="feat" text="Feat" /> `eris fmt` と `eris lsp` を追加
- <Badge type="feat" text="Feat" /> VS Code 拡張機能と Zed 拡張機能（ErisScript を Wasm にコンパイルしたロジック）を追加
- <Badge type="feat" text="Feat" /> 複数のインポータに対応する C ヘッダ取り込みと、Wasm のトップレベルエクスポートに対応

[View all changes from v1.1.0 to v1.2.0 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.1.0...v1.2.0)

## v1.1.0

### General

- <Badge type="feat" text="Feat" /> ブラウザ向け Wasm ターゲット、仮想DOMなしの JSX、`.wasm` の直接インポートに対応
- <Badge type="perf" text="Perf" /> 大規模な最適化を実施
- <Badge type="ci" text="CI" /> macOS のワークフローを分割

[View all changes from v1.0.2 to v1.1.0 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.0.2...v1.1.0)

## v1.0.2

### General

- <Badge type="fix" text="Fix" /> ランタイムのメモリリークとデッドロック、Win32 の UTF-16・環境変数・クォート処理、RC の競合、CLI のエッジケースを修正
- <Badge type="docs" text="Docs" /> 日英ドキュメントを整理し、main への push 時の CI を停止

[View all changes from v1.0.1 to v1.0.2 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.0.1...v1.0.2)

## v1.0.1

### General

- <Badge type="feat" text="Feat" /> Windows で lld-link をスタンドアロン同梱。rt_abi の文字列処理を高速化し、linux-x64 の ubuntu-22.04 対応
- <Badge type="perf" text="Perf" /> コンパイラを最適化し、fib・sieve ベンチマークを改善
- <Badge type="ci" text="CI" /> セルフブートストラップを v1.0.0 リリースのみに切り替え
- <Badge type="ci" text="CI" /> linux-x64 ランナーをブートストラップの GLIBC に合わせて変更

[View all changes from v1.0.0 to v1.0.1 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v1.0.0...v1.0.1)

## v1.0.0

### Note

- 暫定版です。主要な部分は完成していますが、最適化されていません（リリースノートより）

### General

- <Badge type="feat" text="Feat" /> Rust 製ブートストラップコンパイラを撤去し、完全セルフホスト化。CI とリリースも ErisScript 製コンパイラのみに移行
- <Badge type="feat" text="Feat" /> Windows 向け Inno Setup インストーラ（erisscript-windows-x64-setup.exe）を追加

### Compiler

- <Badge type="feat" text="Feat" /> クラッシュ診断、詳細な診断と進捗表示、最適化/タイミング系フラグ、OS パスヘルパーを追加
- <Badge type="perf" text="Perf" /> O0 での LLVMCodeGenLevelNone、字句解析の演算キャッシュ、ランタイムの高速パス、内容アドレス型ビルドキャッシュ

[View all changes from v0.1.0 to v1.0.0 on GitHub ↗](https://github.com/ErisScript/erisscript/compare/v0.1.0...v1.0.0)

## v0.1.0

### General

- <Badge type="feat" text="Feat" /> 初期リリース（ブートストラップ用）。セルフホストゲートを通過（stage1 と stage2 がビット単位で一致）
- <Badge type="feat" text="Feat" /> LLVM 18 を同梱した自己完結パッケージを Windows / Linux / macOS 向けにビルド
