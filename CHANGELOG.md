# v1.5.3（未リリース・`dev` 統合済み）

## General
- Fix (module_link): 循環 import および再 export の解決時に post-order 順に依存して `'... does not export ...'` エラーになる不具合を修正。全モジュールの `exportFinals` を固定点事前計算してからリネームするよう変更（PR #258）
- Feat (check): モジュール依存グラフ `CheckGraphNode` と二重指紋（ファイル内容 `contentHash` / 公開 API シグネチャ `apiHash`、関数・メソッド本体を除外し再 export・循環 import・追加/削除に対応）を導入（`selfhost/check_cache.ers`、PR #258）
- Feat (check): `check-v1` 増分チェックキャッシュを実装。変更なし時は未変更ファイルのエラー・警告を含めて完全再生、関数本体のみ変更時は依存元へ `dep-api-changed` を伝播せず、コンパイラ版/実体変更・設定変更・キャッシュ破損時は全チェック、`ERIS_NO_CACHE=1` を尊重（PR #258）
- Feat (check): `--explain`（`--verbose-cache` / `ERIS_CHECK_EXPLAIN=1`）オプションを追加し、ファイル別の再チェック理由を表示可能にした（PR #258）
- Feat (test): `eris test` に `test-v1` 省略キャッシュを追加。依存が変わらない成功済みの純粋テストのみ `SKIP` して省略件数を表示し、失敗テストおよび時刻・乱数・環境変数・ファイル・通信・FFI・`unsafe` に依存し得るテストは必ず再実行（PR #258）
- Test/CI: `tests/cases/map_linear_scaling.ers` と `scripts/verify_check_cache_parity.py`（Stage 0 null 絞り込み拒否＋`Map` 40k 件 `2.6ms`、および cold / unchanged / body-only / re-export 越し公開型エラー / エラー再生 / 循環 import / 破損回復 / 削除・再追加 / `ERIS_LANG=ja` 設定変更の `ERIS_NO_CACHE=1` 完全一致、Stage 4 テスト省略検証）を `ci.yml` に統合（PR #258: 152/152 passed, stage1/stage2 IR 決定性 OK）
- Bench: `scripts/bench_incremental_check.py` を追加（12 モジュール構成 Linux x64 実測: `cold=9.1ms`, `unchanged=6.8ms`, `1-line body edit=8.3ms`, `public-type change=7.7ms`）
- Feat (cheader): `import { ... } from "./c_dir/main.h";` 形式の相対パス C ヘッダ直接 import に対応。ヘッダの `dirname` を `-I` に自動追加し、正規化絶対パスキーで衝突・キャッシュ陳腐化を防止（既存の `c:...` も維持、C 実装リンクは別途指定）（#260）
- Fix (checker): 直接 `const` 束縛された値型 `struct` のフィールド書き換え（`p.x = ...`, `p.x += ...`, `p.x++` 等）をコンパイルエラーにし、`let`（ローカル変更）または `class`（共有参照変更）へ誘導（`const arr: Vec2[]; arr[0].x = 42;` は維持）（#261）
- Docs (lang): `class` / `struct` / `interface` / `type` の役割分担・値型コピーと `const` ルール・エラー 3 原則（C ABI / Wasm 境界で例外を跨がない指針）および直接 `.h` import 注意点を `docs/error-handling{,.en}.md` と `README.md` / `readme_en.md` に整理（#262）

# v1.5.2

## General
- Fix (soundness): 関数・クロージャ・メソッド呼び出しおよび `new` / `await` を跨いだ際に、変更可能なモジュール変数（`scopes[1]`）およびネスト関数・クロージャ（ホイスティング宣言含む）から代入され得るローカル変数の null 絞り込みを無効化するように修正。サイレントな `0` 読み取りや `--release` での SIGSEGV を防止（#241 / PR #244）
- Fix (codegen): `if (n === null) return;` 等で絞り込まれた `int64?` / `float64?` などの nullable オペランドに対する比較・算術・単項演算で、`i8` の presence タグを参照していた不具合を修正（`emitBinary` / `emitUnary` で `unwrapNullable` を適用）。あわせて `Default` derive トレイト導出と `generics_nullable_result.ers` 回帰テストを追加（#219 / PR #254）
- Perf (runtime): `Map` / `Set` の線形探索（O(n^2)）を、挿入順と既存 ABI オフセットを維持したままオープンアドレス法ハッシュテーブル（SplitMix64 + FNV-1a、負荷率 70% で 2 倍リサイズ、CC/解放時の `buckets` 解放漏れなし）へ置換。20,000 件挿入 `230ms -> 1.96ms`（117 倍）、400,000 件挿入 `65.71ms`（lookup `34.61ms`）（#248 / PR #251）
- Fix (runtime): 深い再帰による無言の `SIGSEGV` を防ぐため、POSIX（`sigaltstack` + `SA_ONSTACK` + `RLIMIT_STACK` 境界判定）および Windows（`SetThreadStackGuarantee` + `EXCEPTION_STACK_OVERFLOW`）で `panic: stack overflow` と直近最大 16 フレーム（`at fn (file:line)`）を stderr へ出力して非ゼロ終了するように修正（#242 / PR #245）
- Fix (ci/linux): Linux x64 プリビルドのビルド環境を `ubuntu-24.04` から `ubuntu-22.04` へ変更し、GLIBC 要件を `GLIBC_2.38` から **`GLIBC_2.34`**（Ubuntu 22.04 / Debian 12 / RHEL 9 以降）へ引き下げ。`scripts/audit_glibc.py` による全 ELF 検査および `ubuntu:22.04` / `debian:12` クリーンコンテナでの `env -i` 起動・ビルド・実行スモークを追加。`README.md` / `readme_en.md` / `docs/build-and-packages{,_ja}.md` を更新（#212 / PR #255）
- Fix (dist/wasm): `linkWasmBinary()` が `detectInstallRoot()` 基準の `bin/lld` および `bin/wasm-ld` を優先検索するよう修正し、Linux パッケージに `bin/wasm-ld -> ld.lld` シンボリックリンクを同梱（サイズ増 0 バイト）＋ `env -i` `--target wasm32` スモークを追加（#249 / PR #252）
- Perf (compiler): ビルドキャッシュ manifest を `v2`（`size\tmtimeMs\thash\tdepPath`）へ拡張し、サイズ・mtime 一致かつ 1 秒以上経過した依存ファイルの全読み込み・UTF-8 ハッシュ計算をスキップ。`O3` パイプラインで重複していた `,function(slp-vectorizer,slp-vectorizer,instcombine)` を整理して `default<O3>`（`ERIS_OPT_PIPELINE` / `ERIS_EXTRA_SLP=1` で切替可）へ変更し、`scripts/bench_compile.py` を追加（#215 / PR #246）
- Feat (dx): `eris lsp` の `textDocument/definition` / `hover` を相対インポート横断（オープンバッファ優先）に、`textDocument/references` をオープン中全ファイル横断に拡張。`scripts/test_lsp_dap.py` にマルチファイル診断および `ERIS_DEBUG_INFO=1` DWARF 検証を追加し、`qa-dx.yml` で PR ビルドの `eris_dx` に対して実行（#218 / PR #247）
- Test (concurrency): `qa-tsan-and-boundaries.yml` に 4 スレッド同時 `atomic` カウンタ / `Map` / `Array` / `mutex` のマルチコア TSan ストレス検証を追加（#250 / PR #253）

v1.5.1からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.5.1...v1.5.2)を参照してください。

# v1.5.1

## General
- Fix: `rt_abi.c` の非アトミック `eris_task_frame_retain` / `eris_task_frame_release` をロックフリー CAS 化し、空実装だった `eris_atomic_begin` / `eris_atomic_end` を再入対応クリティカルセクションとして実装。`sched_post` / `eris_promise_new` / `eris_promise_on_settle` の確保失敗 NULL チェックを追加（#213）
- Fix: `rt_os.c` のプロセス `spawn` 経路で全パイプ FD に `FD_CLOEXEC` を設定（孫プロセスによる EOF 停滞防止）、`read`/`waitpid` に `EINTR` リトライ、OOM 時のバッファ解放漏れ修正、子環境変数 `kv` NULL ガードを追加（#213）
- Perf: `buildCacheKey` が毎回約 6.7MB のコンパイラバイナリ全体をハッシュしていた処理を `statSync(selfExe)` シグネチャへ変更し、既存出力ファイルへの warm cache hit 時に不要な `chmod +x` サブプロセス起動を省略（#215）
- Perf: `release.yml` の Linux x64 バンドルで `ldd` 閉包コピー＋シンボリックリンク保持へ変更し、`libLLVM` / `ld.lld` / `libicudata` 重複と未使用 ICU 70（約 215MB raw）を削減。Windows x64 では未使用の `ld.lld.exe`（88.5MB）を除外（#217）
- Perf: `ci.yml` にドキュメント／サイトのみ PR 向け `paths-ignore` を追加し、`scripts/report_bundle_size.py` を同梱（#217）
- CI/QA: 全ワークフローのブートストラップを `v1.5.0` へ引き上げ、`ci.yml` に `stage1`/`stage2` `--emit-ir` 決定性検証を追加（#214）
- CI/QA: `security-sanitizers.yml` にマルチスレッド `eris_atomic`/`TaskFrame`・>128KB 交互 `spawn` 検証を追加（#213）。TSan ワークフロー・パーサ／チェッカファジングスモーク（#216）、LSP/DAP stdio 結合スモーク（#218）、週次エコシステムスモーク（#222）、GLIBC 上限監査 `scripts/audit_glibc.py`（#212）を追加
- Bench: 120Hz GC フレームペーシング＆JSON パイプラインマクロベンチマーク・`scripts/bench_macro.py`・`bench-macro.yml` を追加（#220）
- Docs/Pkg: `ErisScript/eris-wgpu` `v0.8.0` タグ・`eris-registry#4`・公式サイト `ecosystem.ts` を同期し `scripts/check_ecosystem_versions.py` を追加（#211）。`v1.x` 互換性ポリシー・`scripts/check_std_api_diff.py`（#221）とエラー処理／`eris derive` ガイドライン（#219）を追加

v1.5.0からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.5.0...v1.5.1)を参照してください。

# v1.5.0

## General
- Feat: モバイルパッケージング基盤を追加（`eris build --target android-apk` / `ios-ipa`）。Android は NativeActivity 方式で署名済み APK を生成（arm64-v8a + x86_64、要 Android SDK/NDK）。iOS は Xcode プロジェクトを生成し、macOS では未署名 IPA までビルド（署名はオーナーの Apple Developer アカウントで実施）。詳細は docs/mobile-packaging_ja.md
- Feat: `std:crypto` にRFC 9562の `uuidv4()` とUnix時刻ベースの `uuidv7()` を追加
- Feat: `std:net` の `TcpStream.connect` に省略可能なタイムアウト引数と `TcpStream.setTimeout` を追加し、読み書きのタイムアウトを検出できるようにしました
- Security enhance: `std:crypto` の `constantTimeEqual` をCランタイムの volatile ループに移し、最適化による早期終了・`memcmp` 化を防止（長さ差も早期 return せず結果へ畳み込み）。CRC32 のデータ依存分岐も除去
- Security fix: `std:http` のヘッダー・リクエストライン検証を強化し、管理ヘッダー（`Host`・`Connection`・`Content-Length`・`Transfer-Encoding`）の `headers` 指定を拒否（CR/LF/NUL、不正なヘッダー名、obs-fold、重複 Content-Length/Host、Transfer-Encoding を拒否）
- Security fix: `std:http` の HTTPS クライアントが一時ファイルを予測可能なパスに作成する問題を修正（乱数名の 0700 ディレクトリに隔離し、終了時に削除）
- Security fix: `std:http` の `HttpServer` が分割受信したリクエストと不正リクエストを正しく扱うように修正（Content-Length による本文読み取り、400 応答、切断時のサーバー停止を防止）
- Security fix: `std:http` の HTTP/HTTPS クライアントと `HttpServer` にタイムアウトとサイズ上限を追加（接続 30 秒・全体 120 秒・本文 64 MiB、サーバーは 15 秒アイドル・30 秒期限・64 KiB 上限）
- Fix: Linux で v1.2.1 ブートストラップが selfhost のコンパイル中にヒープ破壊で abort する問題を修正（#104）。チャンネル送信のクローズ時 throw 発行を `panicUnless` クロージャから名前付きメソッド `throwSendOnClosed` に移動（発行されるコードは同一）
- Feat: `install.sh` を `curl | sh` で実行できるようにし、GitHub Releasesからビルド済みアーカイブを取得してインストールするように変更
- Fix: `install.sh` がダウンロードしたアーカイブをリリースの `SHA256SUMS` と照合し、ペイロードを検証してから既存インストールを置き換えるように変更。リリースアセットのないプラットフォーム（Linux arm64 等）はダウンロード前に明示的に拒否
- Fix: Linux All-in-One パッケージに libedit / libtinfo / libbsd / libmd を同梱し、最小構成のシステムでも起動できるようにした。あわせてリリースワークフローのパッケージング検証を強化した（必須部品の欠落・依存の未解決・GLIBC フロア超過を CI で失敗扱いにし、スモークテストを hello のビルド＋実行まで拡張）。Linux x64 の動作要件（glibc 2.38 以上）を README / docs に明記
- Feat: 新標準ライブラリ群を追加（`std:compress` / `std:arena` / `std:concurrency` / `std:ffi` / `std:iter` / `std:math` / `std:simd` / `std:unicode` / `std:web` / `std:redis` / `std:mcp` / `std:ws` / `std:result` / `std:gc`）
- Feat: `std:crypto` に ChaCha20-Poly1305・X25519・AES-256-GCM・SHA-512・Ed25519・BLAKE2b・Argon2id を追加
- Feat: 値構造体の演算子オーバーロード（`__op_<Struct>_<add|sub|mul|div|rem>`、`TY.ValueStruct` 対応）と `eris derive`・`eris dap`（stdio DAP サーバ）・`--target <triple> --sysroot <dir>`・`--workspace` ビルドを追加
- Feat: `--target js|ejs|ts|jsx` 出力および `.js` / `.ejs` / `.ts` / `.jsx` 静的解析インポートを追加（`packages/create-eris-app` 同梱）
- Feat: `ERIS_DEBUG_INFO=1` 時に LLVM 18 DIBuilder で DWARF v4 / CodeView デバッグ情報を出力
- Feat: 増分サイクル GC のポーズ上限・閾値安定化・FPS 自動連動ペーシング（`ERIS_GC_MAX_PAUSE_US` / `std:gc` / `rt_gc.h`）を実装
- Perf: 分岐レンジ伝播 BCE・構造体フィールド TBAA・MIR 定数畳み込み・多ブロック脱出解析（`stk.cls` `OFF_RC=-1` 修正込み）・前処理済み C ヘッダディスクキャッシュ・リンク済みバイナリキャッシュ・`ERIS_LTO=thin`/`ERIS_PGO=gen` を追加
- Perf: リリースビルドの純粋リーフ／純粋自己再帰関数でフレーム追跡呼出を省略し、`fib(40)` を `1.2745s → 0.0070s`（Rust 比 36.93x）・`stage2` ビルド時間を `-43.5%` 高速化
- Perf: `codegen` に早期到達可能性 DCE（`computeLiveFnDecls()`、`ERIS_NO_DCE=1` で無効化可能）を導入し、未使用インポート関数の IR 生成をスキップ
- Docs: `AGENTS.md` および `website/` の v1.5 API 定義を同期

v1.4.3からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.4.3...v1.5.0)を参照してください。

# v1.4.3

## General
- Feat: wasm32 でデスクトップ/Web 共通メインループ用のライブラリフック `eris_web_frame` をエクスポート

v1.4.2からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.4.2...v1.4.3)を参照してください。

# v1.4.2

## General
- Feat: wasm32 のフリースタンディングランタイムと VFS を完成
- Fix: wasm32 の memcpy/memset における size_t の扱いを修正
- Fix: Windows のスタンドアロンエントリシムに exit と PE TLS ディレクトリを追加
- Examples: wgpu_ui_app を同梱の eris-wgpu に移植し、カスタム C ブリッジを廃止。引数なしで実行すると対話ウィンドウを開くようにし、uint8→int の戻り値を修正
- Docs: ErisScript の画像アセットを MIT ライセンスとし、ライセンスメタデータを埋め込み

v1.4.1からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.4.1...v1.4.2)を参照してください。

# v1.4.1

## General
- Chg: Misskey 関連要素を削除（misskey.systems への負荷を削減）
- Dev: update_contributors.mjs を ErisScript でリライト
- Docs: ロードマップ #18 を v1.4.0 リリースに伴い完了として記録

v1.4.0からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.4.0...v1.4.1)を参照してください。

# v1.4.0

## General
- Feat: Wasm Component Model（WIT）と wasm32-wasip2 をサポート
- Feat: コントリビューター＆ Special Thanks カードの自動生成（Misskey 対応）
- Fix: v1.2.1 の CI ブートストラップ互換のため `string.lastIndexOf` の使用を回避

## Tools
- Fix: Zed 拡張機能でシンタックスハイライトが効くように修正

## Docs
- Docs: ErisScript Organization の60項目ロードマップを追加
- Docs: README（日英）・BENCH・ビルド/パッケージ文書を改訂し、examples/ へのリンクを追加
- Docs: マージ方法を追記

v1.3.3からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.3.3...v1.4.0)を参照してください。

# v1.3.3

## General
- Add: プロジェクトに Apache License 2.0 を追加
- Docs: structs ベンチマーク結果を更新

## Compiler
- Feat: export-from による再エクスポート、非リテラルフィールドの型推論、クラスのクロージャフィールドをサポート
- Perf: PlaceLoad/PlaceStore に配列要素の TBAA メタデータを付与

## Tools
- Feat: `eris test` ランナーを追加。LSP でマニフェストの `include_dirs` に対応
- Fix: パッケージのカスタムインストールディレクトリ検出（#3）、絶対パス依存、推移的な `[build]` フラグを修正

v1.3.2からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.3.2...v1.3.3)を参照してください。

# v1.3.2

## General
- Fix: 同梱の std/include/runtime の自動解決と、`eris install` での推移的依存の解決
- Dev: バイリンガルの Issue フォームと PR テンプレートを追加
- Docs: fib のアセンブリ監査、公平なワークロードへの調整、ばらつきを含む v1.3 のメトリクスで BENCH を更新

## Compiler
- Fix: exprSpanTypes をスパン全体でキー化し、実装者0件のインターフェースディスパッチを許可

v1.3.1からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.3.1...v1.3.2)を参照してください。

# v1.3.1

## General
- Fix: Windows の libxml2 用に ICU DLL を同梱

v1.3.0からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.3.0...v1.3.1)を参照してください。

# v1.3.0

## General
- Perf: ベンチマーク 6/6 で Rust を上回る
- Fix: Linux のメモリリークを修正
- Feat: wgpu-native デモを追加

## Standard library
- Chg: std を完全 ErisScript 化（zero-Rust）

## Tools
- Feat: パッケージレジストリと `eris install` / `eris update` / config CLI を追加

v1.2.1からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.2.1...v1.3.0)を参照してください。

# v1.2.1

## General
- Feat: `Error.stack` を追加
- Feat: コンパイラに `--lang` フラグを追加
- CI: CI を近代化し、macos-arm64 のクロスコンパイルを追加

## Standard library
- Fix: std:fs を修正
- Test: std:sqlite のテストと v1.2.0 の回帰テストを追加

## Tools
- Feat: パッケージの Git 依存と resolveBare に対応

v1.2.0からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.2.0...v1.2.1)を参照してください。

# v1.2.0

## General
- CI: macOS のブートストラップを `--emit-ir` + clang 方式に変更し、CI ブートストラップを堅牢化

## Compiler
- Perf: 借用推論（Rule D）、クラスエスケープ時のスタック割り当て（Rule E）、LLVM noalias、高速な str アロケーション、wasm-opt を導入
- Feat: SSO（不滅の空文字列/ASCII-1 + TLS プール）、増分サイクル GC、C ヘッダ前処理の並列化

## Standard library
- Feat: std:bytes / std:crypto / std:sync / std:ui / std:wasm / std:net / std:http / std:sqlite を追加
- Fix: ジェネリッククラスの単相化を修正
- Fix: Windows で std:crypto / std:net 用に bcrypt と ws2_32 をリンク

## Tools
- Feat: `eris fmt` と `eris lsp` を追加
- Feat: VS Code 拡張機能と Zed 拡張機能（ErisScript を Wasm にコンパイルしたロジック）を追加
- Feat: 複数のインポータに対応する C ヘッダ取り込みと、Wasm のトップレベルエクスポートに対応

v1.1.0からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.1.0...v1.2.0)を参照してください。

# v1.1.0

## General
- Feat: ブラウザ向け Wasm ターゲット、仮想DOMなしの JSX、`.wasm` の直接インポートに対応
- Perf: 大規模な最適化を実施
- CI: macOS のワークフローを分割

v1.0.2からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.0.2...v1.1.0)を参照してください。

# v1.0.2

## General
- Fix: ランタイムのメモリリークとデッドロック、Win32 の UTF-16・環境変数・クォート処理、RC の競合、CLI のエッジケースを修正
- Docs: 日英ドキュメントを整理し、main への push 時の CI を停止

v1.0.1からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.0.1...v1.0.2)を参照してください。

# v1.0.1

## General
- Feat: Windows で lld-link をスタンドアロン同梱。rt_abi の文字列処理を高速化し、linux-x64 の ubuntu-22.04 対応
- Perf: コンパイラを最適化し、fib・sieve ベンチマークを改善
- CI: セルフブートストラップを v1.0.0 リリースのみに切り替え
- CI: linux-x64 ランナーをブートストラップの GLIBC に合わせて変更

v1.0.0からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v1.0.0...v1.0.1)を参照してください。

# v1.0.0

## Note
- 暫定版です。主要な部分は完成していますが、最適化されていません（リリースノートより）

## General
- Feat: Rust 製ブートストラップコンパイラを撤去し、完全セルフホスト化。CI とリリースも ErisScript 製コンパイラのみに移行
- Feat: Windows 向け Inno Setup インストーラ（erisscript-windows-x64-setup.exe）を追加

## Compiler
- Feat: クラッシュ診断、詳細な診断と進捗表示、最適化/タイミング系フラグ、OS パスヘルパーを追加
- Perf: O0 での LLVMCodeGenLevelNone、字句解析の演算キャッシュ、ランタイムの高速パス、内容アドレス型ビルドキャッシュ

v0.1.0からの全ての変更は[こちら](https://github.com/ErisScript/erisscript/compare/v0.1.0...v1.0.0)を参照してください。

# v0.1.0

## General
- Feat: 初期リリース（ブートストラップ用）。セルフホストゲートを通過（stage1 と stage2 がビット単位で一致）
- Feat: LLVM 18 を同梱した自己完結パッケージを Windows / Linux / macOS 向けにビルド
