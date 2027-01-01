---
title: "リリースノート"
description: "ErisScript の公式リリースノート。リポジトリの CHANGELOG.md から自動生成しています。"
outline: [2, 2]
---

# リリースノート

リポジトリの [CHANGELOG.md](https://github.com/ErisScript/erisscript/blob/dev/CHANGELOG.md) から自動生成しています。最新バージョンは **v1.4.3** です。

## v1.4.3 <Badge type="latest" text="最新" />

### 一般

- <Badge type="feat" text="新機能" /> wasm32 でデスクトップ/Web 共通メインループ用のライブラリフック `eris_web_frame` をエクスポート

[v1.4.2 → v1.4.3 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.4.2...v1.4.3)

## v1.4.2

### 一般

- <Badge type="feat" text="新機能" /> wasm32 のフリースタンディングランタイムと VFS を完成
- <Badge type="fix" text="修正" /> wasm32 の memcpy/memset における size_t の扱いを修正
- <Badge type="fix" text="修正" /> Windows のスタンドアロンエントリシムに exit と PE TLS ディレクトリを追加
- <Badge type="examples" text="作例" /> wgpu_ui_app を同梱の eris-wgpu に移植し、カスタム C ブリッジを廃止。引数なしで実行すると対話ウィンドウを開くようにし、uint8→int の戻り値を修正
- <Badge type="docs" text="ドキュメント" /> ErisScript の画像アセットを MIT ライセンスとし、ライセンスメタデータを埋め込み

[v1.4.1 → v1.4.2 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.4.1...v1.4.2)

## v1.4.1

### 一般

- <Badge type="change" text="変更" /> Misskey 関連要素を削除（misskey.systems への負荷を削減）
- <Badge type="dev" text="開発" /> update_contributors.mjs を ErisScript でリライト
- <Badge type="docs" text="ドキュメント" /> ロードマップ #18 を v1.4.0 リリースに伴い完了として記録

[v1.4.0 → v1.4.1 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.4.0...v1.4.1)

## v1.4.0

### 一般

- <Badge type="feat" text="新機能" /> Wasm Component Model（WIT）と wasm32-wasip2 をサポート
- <Badge type="feat" text="新機能" /> コントリビューター＆ Special Thanks カードの自動生成（Misskey 対応）
- <Badge type="fix" text="修正" /> v1.2.1 の CI ブートストラップ互換のため `string.lastIndexOf` の使用を回避

### ツール

- <Badge type="fix" text="修正" /> Zed 拡張機能でシンタックスハイライトが効くように修正

### ドキュメント

- <Badge type="docs" text="ドキュメント" /> ErisScript Organization の60項目ロードマップを追加
- <Badge type="docs" text="ドキュメント" /> README（日英）・BENCH・ビルド/パッケージ文書を改訂し、examples/ へのリンクを追加
- <Badge type="docs" text="ドキュメント" /> マージ方法を追記

[v1.3.3 → v1.4.0 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.3.3...v1.4.0)

## v1.3.3

### 一般

- <Badge type="feat" text="追加" /> プロジェクトに Apache License 2.0 を追加
- <Badge type="docs" text="ドキュメント" /> structs ベンチマーク結果を更新

### コンパイラ

- <Badge type="feat" text="新機能" /> export-from による再エクスポート、非リテラルフィールドの型推論、クラスのクロージャフィールドをサポート
- <Badge type="perf" text="性能" /> PlaceLoad/PlaceStore に配列要素の TBAA メタデータを付与

### ツール

- <Badge type="feat" text="新機能" /> `eris test` ランナーを追加。LSP でマニフェストの `include_dirs` に対応
- <Badge type="fix" text="修正" /> パッケージのカスタムインストールディレクトリ検出（#3）、絶対パス依存、推移的な `[build]` フラグを修正

[v1.3.2 → v1.3.3 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.3.2...v1.3.3)

## v1.3.2

### 一般

- <Badge type="fix" text="修正" /> 同梱の std/include/runtime の自動解決と、`eris install` での推移的依存の解決
- <Badge type="dev" text="開発" /> バイリンガルの Issue フォームと PR テンプレートを追加
- <Badge type="docs" text="ドキュメント" /> fib のアセンブリ監査、公平なワークロードへの調整、ばらつきを含む v1.3 のメトリクスで BENCH を更新

### コンパイラ

- <Badge type="fix" text="修正" /> exprSpanTypes をスパン全体でキー化し、実装者0件のインターフェースディスパッチを許可

[v1.3.1 → v1.3.2 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.3.1...v1.3.2)

## v1.3.1

### 一般

- <Badge type="fix" text="修正" /> Windows の libxml2 用に ICU DLL を同梱

[v1.3.0 → v1.3.1 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.3.0...v1.3.1)

## v1.3.0

### 一般

- <Badge type="perf" text="性能" /> ベンチマーク 6/6 で Rust を上回る
- <Badge type="fix" text="修正" /> Linux のメモリリークを修正
- <Badge type="feat" text="新機能" /> wgpu-native デモを追加

### 標準ライブラリ

- <Badge type="change" text="変更" /> std を完全 ErisScript 化（zero-Rust）

### ツール

- <Badge type="feat" text="新機能" /> パッケージレジストリと `eris install` / `eris update` / config CLI を追加

[v1.2.1 → v1.3.0 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.2.1...v1.3.0)

## v1.2.1

### 一般

- <Badge type="feat" text="新機能" /> `Error.stack` を追加
- <Badge type="feat" text="新機能" /> コンパイラに `--lang` フラグを追加
- <Badge type="ci" text="CI" /> CI を近代化し、macos-arm64 のクロスコンパイルを追加

### 標準ライブラリ

- <Badge type="fix" text="修正" /> std:fs を修正
- <Badge type="test" text="テスト" /> std:sqlite のテストと v1.2.0 の回帰テストを追加

### ツール

- <Badge type="feat" text="新機能" /> パッケージの Git 依存と resolveBare に対応

[v1.2.0 → v1.2.1 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.2.0...v1.2.1)

## v1.2.0

### 一般

- <Badge type="ci" text="CI" /> macOS のブートストラップを `--emit-ir` + clang 方式に変更し、CI ブートストラップを堅牢化

### コンパイラ

- <Badge type="perf" text="性能" /> 借用推論（Rule D）、クラスエスケープ時のスタック割り当て（Rule E）、LLVM noalias、高速な str アロケーション、wasm-opt を導入
- <Badge type="feat" text="新機能" /> SSO（不滅の空文字列/ASCII-1 + TLS プール）、増分サイクル GC、C ヘッダ前処理の並列化

### 標準ライブラリ

- <Badge type="feat" text="新機能" /> std:bytes / std:crypto / std:sync / std:ui / std:wasm / std:net / std:http / std:sqlite を追加
- <Badge type="fix" text="修正" /> ジェネリッククラスの単相化を修正
- <Badge type="fix" text="修正" /> Windows で std:crypto / std:net 用に bcrypt と ws2_32 をリンク

### ツール

- <Badge type="feat" text="新機能" /> `eris fmt` と `eris lsp` を追加
- <Badge type="feat" text="新機能" /> VS Code 拡張機能と Zed 拡張機能（ErisScript を Wasm にコンパイルしたロジック）を追加
- <Badge type="feat" text="新機能" /> 複数のインポータに対応する C ヘッダ取り込みと、Wasm のトップレベルエクスポートに対応

[v1.1.0 → v1.2.0 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.1.0...v1.2.0)

## v1.1.0

### 一般

- <Badge type="feat" text="新機能" /> ブラウザ向け Wasm ターゲット、仮想DOMなしの JSX、`.wasm` の直接インポートに対応
- <Badge type="perf" text="性能" /> 大規模な最適化を実施
- <Badge type="ci" text="CI" /> macOS のワークフローを分割

[v1.0.2 → v1.1.0 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.0.2...v1.1.0)

## v1.0.2

### 一般

- <Badge type="fix" text="修正" /> ランタイムのメモリリークとデッドロック、Win32 の UTF-16・環境変数・クォート処理、RC の競合、CLI のエッジケースを修正
- <Badge type="docs" text="ドキュメント" /> 日英ドキュメントを整理し、main への push 時の CI を停止

[v1.0.1 → v1.0.2 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.0.1...v1.0.2)

## v1.0.1

### 一般

- <Badge type="feat" text="新機能" /> Windows で lld-link をスタンドアロン同梱。rt_abi の文字列処理を高速化し、linux-x64 の ubuntu-22.04 対応
- <Badge type="perf" text="性能" /> コンパイラを最適化し、fib・sieve ベンチマークを改善
- <Badge type="ci" text="CI" /> セルフブートストラップを v1.0.0 リリースのみに切り替え
- <Badge type="ci" text="CI" /> linux-x64 ランナーをブートストラップの GLIBC に合わせて変更

[v1.0.0 → v1.0.1 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.0.0...v1.0.1)

## v1.0.0

### 注意

- 暫定版です。主要な部分は完成していますが、最適化されていません（リリースノートより）

### 一般

- <Badge type="feat" text="新機能" /> Rust 製ブートストラップコンパイラを撤去し、完全セルフホスト化。CI とリリースも ErisScript 製コンパイラのみに移行
- <Badge type="feat" text="新機能" /> Windows 向け Inno Setup インストーラ（erisscript-windows-x64-setup.exe）を追加

### コンパイラ

- <Badge type="feat" text="新機能" /> クラッシュ診断、詳細な診断と進捗表示、最適化/タイミング系フラグ、OS パスヘルパーを追加
- <Badge type="perf" text="性能" /> O0 での LLVMCodeGenLevelNone、字句解析の演算キャッシュ、ランタイムの高速パス、内容アドレス型ビルドキャッシュ

[v0.1.0 → v1.0.0 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v0.1.0...v1.0.0)

## v0.1.0

### 一般

- <Badge type="feat" text="新機能" /> 初期リリース（ブートストラップ用）。セルフホストゲートを通過（stage1 と stage2 がビット単位で一致）
- <Badge type="feat" text="新機能" /> LLVM 18 を同梱した自己完結パッケージを Windows / Linux / macOS 向けにビルド
