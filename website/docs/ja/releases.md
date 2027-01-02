---
title: "リリースノート"
description: "ErisScript の公式リリースノート。リポジトリの CHANGELOG.md から自動生成しています。"
outline: [2, 2]
---

# リリースノート

リポジトリの [CHANGELOG.md](https://github.com/ErisScript/erisscript/blob/dev/CHANGELOG.md) から自動生成しています。最新バージョンは **v1.5.1** です。

## v1.5.1 <Badge type="latest" text="最新" />

### 一般

- <Badge type="fix" text="修正" /> `rt_abi.c` の非アトミック `eris_task_frame_retain` / `eris_task_frame_release` をロックフリー CAS 化し、空実装だった `eris_atomic_begin` / `eris_atomic_end` を再入対応クリティカルセクションとして実装。`sched_post` / `eris_promise_new` / `eris_promise_on_settle` の確保失敗 NULL チェックを追加（#213）
- <Badge type="fix" text="修正" /> `rt_os.c` のプロセス `spawn` 経路で全パイプ FD に `FD_CLOEXEC` を設定（孫プロセスによる EOF 停滞防止）、`read`/`waitpid` に `EINTR` リトライ、OOM 時のバッファ解放漏れ修正、子環境変数 `kv` NULL ガードを追加（#213）
- <Badge type="perf" text="性能" /> `buildCacheKey` が毎回約 6.7MB のコンパイラバイナリ全体をハッシュしていた処理を `statSync(selfExe)` シグネチャへ変更し、既存出力ファイルへの warm cache hit 時に不要な `chmod +x` サブプロセス起動を省略（#215）
- <Badge type="perf" text="性能" /> `release.yml` の Linux x64 バンドルで `ldd` 閉包コピー＋シンボリックリンク保持へ変更し、`libLLVM` / `ld.lld` / `libicudata` 重複と未使用 ICU 70（約 215MB raw）を削減。Windows x64 では未使用の `ld.lld.exe`（88.5MB）を除外（#217）
- <Badge type="perf" text="性能" /> `ci.yml` にドキュメント／サイトのみ PR 向け `paths-ignore` を追加し、`scripts/report_bundle_size.py` を同梱（#217）
- CI/QA: 全ワークフローのブートストラップを `v1.5.0` へ引き上げ、`ci.yml` に `stage1`/`stage2` `--emit-ir` 決定性検証を追加（#214）
- CI/QA: `security-sanitizers.yml` にマルチスレッド `eris_atomic`/`TaskFrame`・>128KB 交互 `spawn` 検証を追加（#213）。TSan ワークフロー・パーサ／チェッカファジングスモーク（#216）、LSP/DAP stdio 結合スモーク（#218）、週次エコシステムスモーク（#222）、GLIBC 上限監査 `scripts/audit_glibc.py`（#212）を追加
- <Badge type="info" text="Bench" /> 120Hz GC フレームペーシング＆JSON パイプラインマクロベンチマーク・`scripts/bench_macro.py`・`bench-macro.yml` を追加（#220）
- Docs/Pkg: `ErisScript/eris-wgpu` `v0.8.0` タグ・`eris-registry#4`・公式サイト `ecosystem.ts` を同期し `scripts/check_ecosystem_versions.py` を追加（#211）。`v1.x` 互換性ポリシー・`scripts/check_std_api_diff.py`（#221）とエラー処理／`eris derive` ガイドライン（#219）を追加

[v1.5.0 → v1.5.1 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.5.0...v1.5.1)

## v1.5.0

### 一般

- <Badge type="feat" text="新機能" /> モバイルパッケージング基盤を追加（`eris build --target android-apk` / `ios-ipa`）。Android は NativeActivity 方式で署名済み APK を生成（arm64-v8a + x86_64、要 Android SDK/NDK）。iOS は Xcode プロジェクトを生成し、macOS では未署名 IPA までビルド（署名はオーナーの Apple Developer アカウントで実施）。詳細は docs/mobile-packaging_ja.md
- <Badge type="feat" text="新機能" /> `std:crypto` にRFC 9562の `uuidv4()` とUnix時刻ベースの `uuidv7()` を追加
- <Badge type="feat" text="新機能" /> `std:net` の `TcpStream.connect` に省略可能なタイムアウト引数と `TcpStream.setTimeout` を追加し、読み書きのタイムアウトを検出できるようにしました
- <Badge type="feat" text="セキュリティ改善" /> `std:crypto` の `constantTimeEqual` をCランタイムの volatile ループに移し、最適化による早期終了・`memcmp` 化を防止（長さ差も早期 return せず結果へ畳み込み）。CRC32 のデータ依存分岐も除去
- <Badge type="fix" text="セキュリティ修正" /> `std:http` のヘッダー・リクエストライン検証を強化し、管理ヘッダー（`Host`・`Connection`・`Content-Length`・`Transfer-Encoding`）の `headers` 指定を拒否（CR/LF/NUL、不正なヘッダー名、obs-fold、重複 Content-Length/Host、Transfer-Encoding を拒否）
- <Badge type="fix" text="セキュリティ修正" /> `std:http` の HTTPS クライアントが一時ファイルを予測可能なパスに作成する問題を修正（乱数名の 0700 ディレクトリに隔離し、終了時に削除）
- <Badge type="fix" text="セキュリティ修正" /> `std:http` の `HttpServer` が分割受信したリクエストと不正リクエストを正しく扱うように修正（Content-Length による本文読み取り、400 応答、切断時のサーバー停止を防止）
- <Badge type="fix" text="セキュリティ修正" /> `std:http` の HTTP/HTTPS クライアントと `HttpServer` にタイムアウトとサイズ上限を追加（接続 30 秒・全体 120 秒・本文 64 MiB、サーバーは 15 秒アイドル・30 秒期限・64 KiB 上限）
- <Badge type="fix" text="修正" /> Linux で v1.2.1 ブートストラップが selfhost のコンパイル中にヒープ破壊で abort する問題を修正（#104）。チャンネル送信のクローズ時 throw 発行を `panicUnless` クロージャから名前付きメソッド `throwSendOnClosed` に移動（発行されるコードは同一）
- <Badge type="feat" text="新機能" /> `install.sh` を `curl | sh` で実行できるようにし、GitHub Releasesからビルド済みアーカイブを取得してインストールするように変更
- <Badge type="fix" text="修正" /> `install.sh` がダウンロードしたアーカイブをリリースの `SHA256SUMS` と照合し、ペイロードを検証してから既存インストールを置き換えるように変更。リリースアセットのないプラットフォーム（Linux arm64 等）はダウンロード前に明示的に拒否
- <Badge type="fix" text="修正" /> Linux All-in-One パッケージに libedit / libtinfo / libbsd / libmd を同梱し、最小構成のシステムでも起動できるようにした。あわせてリリースワークフローのパッケージング検証を強化した（必須部品の欠落・依存の未解決・GLIBC フロア超過を CI で失敗扱いにし、スモークテストを hello のビルド＋実行まで拡張）。Linux x64 の動作要件（glibc 2.38 以上）を README / docs に明記
- <Badge type="feat" text="新機能" /> 新標準ライブラリ群を追加（`std:compress` / `std:arena` / `std:concurrency` / `std:ffi` / `std:iter` / `std:math` / `std:simd` / `std:unicode` / `std:web` / `std:redis` / `std:mcp` / `std:ws` / `std:result` / `std:gc`）
- <Badge type="feat" text="新機能" /> `std:crypto` に ChaCha20-Poly1305・X25519・AES-256-GCM・SHA-512・Ed25519・BLAKE2b・Argon2id を追加
- <Badge type="feat" text="新機能" /> 値構造体の演算子オーバーロード（`__op_<Struct>_<add|sub|mul|div|rem>`、`TY.ValueStruct` 対応）と `eris derive`・`eris dap`（stdio DAP サーバ）・`--target <triple> --sysroot <dir>`・`--workspace` ビルドを追加
- <Badge type="feat" text="新機能" /> `--target js|ejs|ts|jsx` 出力および `.js` / `.ejs` / `.ts` / `.jsx` 静的解析インポートを追加（`packages/create-eris-app` 同梱）
- <Badge type="feat" text="新機能" /> `ERIS_DEBUG_INFO=1` 時に LLVM 18 DIBuilder で DWARF v4 / CodeView デバッグ情報を出力
- <Badge type="feat" text="新機能" /> 増分サイクル GC のポーズ上限・閾値安定化・FPS 自動連動ペーシング（`ERIS_GC_MAX_PAUSE_US` / `std:gc` / `rt_gc.h`）を実装
- <Badge type="perf" text="性能" /> 分岐レンジ伝播 BCE・構造体フィールド TBAA・MIR 定数畳み込み・多ブロック脱出解析（`stk.cls` `OFF_RC=-1` 修正込み）・前処理済み C ヘッダディスクキャッシュ・リンク済みバイナリキャッシュ・`ERIS_LTO=thin`/`ERIS_PGO=gen` を追加
- <Badge type="perf" text="性能" /> リリースビルドの純粋リーフ／純粋自己再帰関数でフレーム追跡呼出を省略し、`fib(40)` を `1.2745s → 0.0070s`（Rust 比 36.93x）・`stage2` ビルド時間を `-43.5%` 高速化
- <Badge type="perf" text="性能" /> `codegen` に早期到達可能性 DCE（`computeLiveFnDecls()`、`ERIS_NO_DCE=1` で無効化可能）を導入し、未使用インポート関数の IR 生成をスキップ
- <Badge type="docs" text="ドキュメント" /> `AGENTS.md` および `website/` の v1.5 API 定義を同期

[v1.4.3 → v1.5.0 の全変更を GitHub で見る ↗](https://github.com/ErisScript/erisscript/compare/v1.4.3...v1.5.0)

## v1.4.3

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
