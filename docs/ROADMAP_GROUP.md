# ErisScript Organization 統合ロードマップ（全 60 項目）

本ドキュメントは **ErisScript Organization** 全体（コンパイラ本体 `erisscript` および周辺公式リポジトリ群 `eris-wgpu` / `wgpui-kit` / `eriten` / `eris-editors` / `eris-registry` / `ErisScript.github.io`、ならびに今後の新規公式パッケージ）の展開計画を **6 カテゴリ × 10 項目 = 全 60 項目** に整理した技術・エコシステムロードマップです。

---

## 現在のベースライン（2026-12-30 時点）

| リポジトリ | 最新バージョン | 主な役割・状態 |
| --- | --- | --- |
| `ErisScript/erisscript` | `v1.3.3` | 完全セルフホスト LLVM 18 AOT コンパイラ・最小 C11 ランタイム・21 標準モジュール・`92/92` テスト通過・`Stage 2 == Stage 3` 固定点一致 |
| `ErisScript/eris-wgpu` | `v0.3.0` | `wgpu-native` 2D GPU 描画ライブラリ（事前コンパイル済みブリッジ同梱） |
| `ErisScript/eriten` | `v0.2.1` | Ebiten v2 互換 2D ゲームエンジン（`eris-wgpu` 基盤・テキスト・ベクタ・PNG・WAV） |
| `ErisScript/eris-editors` | `v1.3.3` | VS Code / Open VSX / Zed / Neovim 公式拡張（2.1 KB ErisScript Wasm コア＋`eris lsp` 連携） |
| `ErisScript/eris-registry` | 運用中 | SHA-256 検証付き公式パッケージインデックス（PR 自動検証） |
| `ErisScript/ErisScript.github.io` | 運用中 | shadcn/ui CSS 全面改修済み公式サイト（ドキュメント・レジストリ統合・`v1.3.3` ベンチマーク公開） |

### 既知の課題
- **`std:*` 標準ライブラリのテスト不足**: 各標準モジュール（`std:http`・`std:net`・`std:fs`・`std:json` 等）にはモジュール単位のテストが存在せず、ごく一部のスモークテストに依存している。標準モジュールごとの回帰テスト整備が必要（`#29` `std:test` 強化と連携）。

### バージョニング方針（SemVer）
- **`a`（Major）**: 破壊的・大規模な言語仕様／ランタイム変更
- **`b`（Minor）**: 中規模な機能追加・互換性に差異が生じ得る変更
- **`c`（Patch）**: 小規模な改善・バグ修正・最適化

---

## フェーズ全体像

| フェーズ | 対象バージョン目安 | テーマ |
| --- | --- | --- |
| **Phase 1** | `v1.3.x – v1.4.x` | 基盤強化・UI ツールキット（`wgpui-kit`）・ドキュメント・ストア公開・LSP/テスト拡充 |
| **Phase 2** | `v1.5.x – v1.6.x` | 言語表現力（`match` / `enum` / Tuple / Trait）・TLS/HTTP2・デバッグ情報・ロックファイル |
| **Phase 3** | `v1.7.x – v1.9.x` | 増分ビルド・WASI Preview 2・3D/Compute・公式 Web/DB/AI パッケージ・Playground |
| **Phase 4** | `v2.0.0` | 正式仕様書・Edition 制度・モバイル/エッジ/組み込み安定化・LTS 体制確立 |

---

## 1. 言語仕様・型システム（`#01`–`#10`）

### #01 Pattern Matching（`match` 式・網羅性検査）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P0
- **内容**: タグ付き Union / `enum` / リテラル / 構造体パターン・ガード条件（`if`）付きの `match` 式を導入し、未処理ケースをコンパイルエラーとして検出する。
- **完了条件**: 網羅性検査テスト・ネストパターンテスト・LLVM 最適化（Jump Table 化）確認。

### #02 Trait / Interface デフォルト実装・ジェネリック制約
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P0
- **内容**: `interface` へのデフォルトメソッド実装と `function foo<T extends Comparable>(x: T)` 形式の型制約を単相化パイプラインに統合する。
- **完了条件**: 制約違反の静的エラー報告と、`std` コレクションの汎用ソート/比較での利用。

### #03 Tuple 型 & 構造化分割代入
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: 値型としての固定長 Tuple（`[int, string]`）および `const [a, b] = pair()` / `const { x, y } = obj` 分割代入をパーサ〜MIR〜Codegen まで完全実装する。
- **完了条件**: 関数多値戻り値・ループ内分割・ネスト分割・`const`/`let` すべてでテスト通過。

### #04 `const` 評価・コンパイル時計算（`comptime`）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 3 (`v1.7.0`) | **優先度**: P1
- **内容**: 副作用のない定数関数・定数テーブル・ビットマスクをコンパイル時に評価し、バイナリの `.rodata` へ直接埋め込む。
- **完了条件**: ルックアップテーブルや CRC/ハッシュ定数が実行時コストゼロで生成されること。

### #05 `enum`（値付き・タグ付き列挙型）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: 整数/文字列バックド `enum` とデータ保持型（ADT）`enum` を統合し、`switch` / `match` の網羅チェックと連携させる。
- **完了条件**: C ABI 互換の `repr(i32)` 指定と、データ付きバリアントの RC 解放漏れゼロ検証。

### #06 イテレータプロトコル & 遅延シーケンス融合
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.6.0`) | **優先度**: P1
- **内容**: `Iterable<T>` と遅延チェーン（`map` / `filter` / `take` / `zip` / `fold`）を単一ループへインライン展開し、中間配列アロケーションを排除する。
- **完了条件**: `arr.iter().filter(...).map(...).sum()` が手書き `for` ループと同等の機械語になること。

### #07 `Result<T, E>` & エラー伝播エルゴノミクス
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: 標準 `Result<T, E>` 型をファーストクラス化し、型安全なエラー合成・変換ヘルパー（`map`, `andThen`, `unwrapOr`）と明確なエラー診断を提供する。
- **完了条件**: `std:fs` / `std:net` / `std:http` の新規 API が `Result<T, E>` を統一採用。

### #08 モジュール可視性 & マルチパッケージワークスペース
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P1
- **内容**: `internal` / パッケージ内可視性制御と、`eris.toml` の `[workspace]` による複数メンバー一括チェック・ビルド・テストに対応する。
- **完了条件**: 3 パッケージ以上のモノレポで `eris build --workspace` と `eris test --workspace` が動作。

### #09 演算子オーバーロード（値型 `struct` 向け）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 3 (`v1.7.0`) | **優先度**: P2
- **内容**: `Vec2` / `Vec3` / `Mat4` / `Decimal` / `Duration` など数学・金融値型向けに、明示的宣言による安全な演算子オーバーロードを許可する。
- **完了条件**: インライン展開後に手書き関数と同等の速度（SIMD 化阻害なし）を確認。

### #10 マクロ / コンパイル時コード生成（`derive`）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 3 (`v1.8.0`) | **優先度**: P2
- **内容**: `derive(Json, Debug, Eq, Hash, Clone)` など定型コードを生成する決定的・サンドボックス化されたコンパイル時拡張を導入する。
- **完了条件**: 任意 I/O を禁止した上で `std:json` の型安全シリアライズが自動生成可能。

---

## 2. コンパイラ・最適化・ランタイム（`#11`–`#20`）

### #11 増分コンパイル・関数単位キャッシュ
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P0
- **内容**: モジュール/関数ごとのハッシュ依存グラフを永続化し、変更箇所のみ再型検査・再 LLVM 出力してリンクする。
- **完了条件**: 100 ファイル規模で 1 行修正後のリビルドが `< 150 ms`（Linux x64）。

### #12 Escape Analysis & スタック昇格
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.6.0`) | **優先度**: P0
- **内容**: 関数外へ脱出しない短命オブジェクト・クロージャ環境・小配列をヒープ確保からスタック確保へ自動昇格し、RC 操作を完全除去する。
- **完了条件**: クロージャ多用・UI ツリー構築系ベンチで `malloc` 回数が 50% 以上削減。

### #13 配列境界チェック除去（BCE）＆自動 SIMD ベクトル化強化
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: ループ範囲解析（`0 <= i < arr.length`）による境界チェック除去と、TBAA メタデータの全プリミティブ配列・構造体配列への横展開を行う。
- **完了条件**: 主要数値・配列カーネルで `gcc -O3` / `rustc -O` 比 `1.0×` 前後を維持・改善。

### #14 決定的 Arena / Region アロケータ
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P1
- **内容**: フレーム単位・リクエスト単位で O(1) 一括解放できる `Arena` をランタイムと `std` に追加し、ゲーム/GUI/HTTP のメモリ断片化を防ぐ。
- **完了条件**: `wgpui-kit` / `eriten` の 1 フレーム一時確保が 0 個の個別 `free` で完了。

### #15 クロスコンパイル標準対応
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.6.0`) | **優先度**: P1
- **内容**: 単一ホストから `--target x86_64-pc-windows-gnu` / `aarch64-apple-darwin` / `aarch64-linux-android` / `aarch64-unknown-linux-gnu` を出力する sysroot 解決機構。
- **完了条件**: Linux x64 上で Android arm64 / Windows x64 向けバイナリを 1 コマンド生成。

### #16 DWARF / PDB デバッグ情報生成 & DAP 対応
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P0
- **内容**: `--debug` 時に LLVM `DIBuilder` 相当の行番号・ローカル変数・型デバッグ情報を埋め込み、`lldb` / `gdb` / VS Code ステップ実行を可能にする。
- **完了条件**: ブレークポイント・スタックトレース・変数インスペクトが主要 3 OS で動作。

### #17 PGO（Profile-Guided Optimization）& ThinLTO 統合
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 3 (`v1.7.0`) | **優先度**: P2
- **内容**: `--pgo-gen` / `--pgo-use` および `--lto=thin` フラグを追加し、コンパイラ自身と大規模アプリの実行性能を底上げする。
- **完了条件**: セルフホストコンパイル速度または実行ベンチで再現可能な 5〜15% 改善。

### #18 [x] Wasm Component Model (WIT) & WASI Preview 2 出力（完了：`v1.4.0` 先行対応）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0` 完了 / 当初予定 Phase 3 `v1.8.0`) | **優先度**: P1
- **内容**: `--target wasm32-wasip2`、`--wit`、`--world`、`--zed-api-version`、`--wasm-custom-section`、`eris wit`（WIT パーサ＆Canonical ABI バインディング生成）、`liberis_rt_wasm_component.a`（`env` import ゼロ）を純 ErisScript セルフホスト実装。
- **完了条件**: `wasmparser` / `wit_component::decode()` で検証済みの Component バイナリを純 ErisScript コンパイラで生成可能（`zed:extension` `since_v0.6.0` / `zed:api-version = 0.7.0` 互換確認済み）。

### #19 Work-stealing マルチスレッドランタイム & 構造化並行性
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.6.0`) | **優先度**: P1
- **内容**: キャンセル伝播付き `TaskGroup` / `CancelToken` / タイムアウトと work-stealing スケジューラで高負荷サーバーのレイテンシを安定化する。
- **完了条件**: 数千並行タスク＋キャンセル時のリークゼロ・TSan クリーン確認。

### #20 継続的ベンチマーク自動回帰検知
- **対象**: `ErisScript/erisscript`・`ErisScript.github.io` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P1
- **内容**: リリース/PR ごとに Linux/macOS/Windows でラウンドロビン計測＋統計分散を記録し、5% 以上の退行を自動検出、公式サイト JSON を自動更新する。
- **完了条件**: 計測結果の履歴グラフと自動 PR 通知が稼働。

---

## 3. 標準ライブラリ（`std:*`）拡充（`#21`–`#30`）

### #21 `std:http` HTTP/2・TLS（HTTPS）・WebSocket 標準化
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P0
- **内容**: 現行 HTTP/1.1 に加え、TLS 1.3（OpenSSL / rustls C-FFI / SChannel / SecureTransport 抽象化）・HTTP/2・WebSocket クライアント/サーバーを実装する。
- **完了条件**: `https://` API 通信と WebSocket 双方向チャットが外部依存ゼロで動作。

### #22 `std:crypto` 拡張（モダン暗号プリミティブ）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P1
- **内容**: 既存の SHA-256 / HMAC / CSPRNG に加え、Ed25519 署名・X25519 鍵交換・AES-256-GCM・ChaCha20-Poly1305・Argon2id を提供する。
- **完了条件**: RFC テストベクタ 100% 一致と、パッケージ署名検証での実利用。

### #23 `std:compress`（gzip / deflate / zstd / tar / zip）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P1
- **内容**: パッケージ展開やアセット読み込みを外部 `tar`/`unzip` コマンド依存から脱却させるため、圧縮・アーカイブ API を標準同梱する。
- **完了条件**: `eris install` と `eris update` の外部プロセス依存を削減・高速化。

### #24 `std:log` / `std:trace`（構造化ログ・計測）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P1
- **内容**: ログレベル・JSON 構造化出力・スパン計測（OpenTelemetry 互換トレース ID）を統一インターフェースで提供する。
- **完了条件**: コンパイラ内部診断と `eris-web` リクエストログの双方で利用可能。

### #25 `std:cli`（引数パーサ・サブコマンド・補完生成）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P1
- **内容**: 型安全なフラグ・サブコマンド定義、自動 `--help` 生成、bash/zsh/fish/PowerShell 補完スクリプト出力を標準化する。
- **完了条件**: `eris` 本体 CLI の補完出力 (`eris completions`) にも dogfooding 適用。

### #26 `std:datetime`（タイムゾーン・ISO 8601・Duration）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P1
- **内容**: IANA タイムゾーン・UTC/ローカル変換・RFC 3339 / ISO 8601 パース＆整形・安全な加減算を提供する。
- **完了条件**: うるう年・DST 境界を含む単体テスト全件通過。

### #27 `std:math` / `std:simd`（明示的ベクトル型 & 線形代数）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.6.0`) | **優先度**: P1
- **内容**: `f32x4` / `f64x2` / `i32x4` の明示的 SIMD 演算、2D/3D 行列・クォータニオン・決定論的 PRNG（Xoshiro256++）を標準提供する。
- **完了条件**: SSE4.2 / AVX2 / NEON で LLVM ベクトル命令が出力されることを `objdump` で確認。

### #28 `std:ffi` 強化（コールバック・ビットフィールド・`dlopen`）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P1
- **内容**: ErisScript 関数を C 関数ポインタとして渡す仕組み、動的ライブラリロード（`dlopen` / `LoadLibraryW`）、構造体パッキング指定を強化する。
- **完了条件**: GLFW / SDL3 / SQLite コールバック API が C シムなしで直接呼び出し可能。

### #29 `std:test` 強化（ベンチ・スナップショット・カバレッジ）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: `eris test --bench`、ゴールデンファイルのスナップショット比較、LLVM Source-based Coverage 出力（lcov）を追加する。
- **完了条件**: `erisscript`・`eris-wgpu`・`wgpui-kit`・`eriten` の CI でカバレッジ計測稼働。

### #30 `std:unicode` / `std:i18n`（書記素幅・正規化・ロケール）
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 3 (`v1.7.0`) | **優先度**: P2
- **内容**: NFC/NFD 正規化・CJK/絵文字の正確な表示幅（Unicode Width）・日付/数値のロケール整形を提供する。
- **完了条件**: `wgpui-kit` のテキスト折り返し・カーソル移動で日本語＋絵文字を正確に処理。

---

## 4. GUI・グラフィックス・ゲーム基盤（`#31`–`#40`）

### #31 `wgpui-kit` 移植（ErisScript 公式 GPU UI ツールキット）
- **対象**: `ErisScript/wgpui-kit`（新規） | **フェーズ**: Phase 1 (`v0.1.0` → `v0.5.0`) | **優先度**: P0
- **内容**: `eris-wgpu` 基盤上に、WGPUI/GPUI Kit 思想のハイブリッド即時/保持型 UI フレームワーク＋shadcn 風テーマ・コンポーネント群（Button / Input / Badge / Card / Tabs / Table / Dialog / ScrollView / SplitPane 等）を **JSX / チェーンメソッド両対応** で構築する。
- **完了条件**: 全コンポーネントの単体テスト・ヘッドレス GPU レンダリング検証 PNG・公式レジストリ登録。

### #32 `eris-wgpu` 統一ウィンドウ＆入力レイヤー
- **対象**: `ErisScript/eris-wgpu` | **フェーズ**: Phase 1 (`v0.4.0`) | **優先度**: P0
- **内容**: Win32 / Cocoa / Wayland / X11 / Android NativeWindow の Surface 作成・リサイズ・HiDPI スケール・キーボード/マウス/タッチ/ドロップイベントを統一 API で提供する。
- **完了条件**: Windows / Linux / macOS で同一コードのウィンドウアプリが 60fps 以上で動作。

### #33 `eris-wgpu` 3D レンダリングパイプライン
- **対象**: `ErisScript/eris-wgpu` | **フェーズ**: Phase 3 (`v0.6.0`) | **優先度**: P1
- **内容**: 深度バッファ・頂点/インデックスバッファ・PBR マテリアル・透視投影カメラ・glTF 2.0 ローダー・シャドウマップを追加する。
- **完了条件**: 3D モデル描画＋カメラ操作のサンプルが `wgpui-kit` の `WgpuSurface` 内でも動作。

### #34 `eris-wgpu` Compute Shader API
- **対象**: `ErisScript/eris-wgpu` | **フェーズ**: Phase 2 (`v0.5.0`) | **優先度**: P1
- **内容**: WGSL Compute Pipeline・Storage Buffer・Indirect Draw・GPU→CPU Readback API を公開し、GPU 並列計算を ErisScript から直接扱えるようにする。
- **完了条件**: GPU パーティクル 100,000 点シミュレーションと画像フィルタのサンプル稼働。

### #35 `eris-wgpu` プリビルド全 OS 自動拡充
- **対象**: `ErisScript/eris-wgpu` | **フェーズ**: Phase 1 (`v0.4.0`) | **優先度**: P0
- **内容**: 現行 Linux x64 / Windows x64 に加え、macOS arm64/x64・Linux arm64・Windows arm64・Android arm64 のプリビルド `liberis_wgpu` を CI で自動添付する。
- **完了条件**: ユーザーが C コンパイラ一切不要で全主要 OS にて `eris-wgpu` / `wgpui-kit` / `eriten` をビルド可能。

### #36 `wgpui-kit` テキスト整形＆日本語 IME 対応
- **対象**: `ErisScript/wgpui-kit` | **フェーズ**: Phase 2 (`v0.3.0`) | **優先度**: P0
- **内容**: DirectWrite / CoreText / Pango+HarfBuzz との軽量ブリッジによるグリフアトラスキャッシュ・CJK フォールバック・折り返し・範囲選択・IME 変換中描画を実装する。
- **完了条件**: 日本語・英語・絵文字混在の `TextInput` / `TextArea` で自然な入力・編集が可能。

### #37 `wgpui-kit` 高度コンポーネント & アクセシビリティ
- **対象**: `ErisScript/wgpui-kit` | **フェーズ**: Phase 2 (`v0.4.0`) | **優先度**: P1
- **内容**: 100,000 行対応の仮想リスト・ソート可能 DataTable・ドッキングペイン・コマンドパレット・Toast・AccessKit 互換アクセシビリティツリーを実装する。
- **完了条件**: 10 万行リストを 60fps でスクロール可能・キーボード操作完備。

### #38 `eriten` 高度 2D ゲーム機能
- **対象**: `ErisScript/eriten` | **フェーズ**: Phase 2 (`v0.3.0`) | **優先度**: P1
- **内容**: カスタム WGSL シェーダマテリアル（Kage 風）・Tiled マップローダー・スプライトアニメーション・ゲームパッド振動・ミキサー/空間オーディオを拡充する。
- **完了条件**: 本格的な 2D アクション / RPG プロトタイプが外部依存なしで制作可能。

### #39 `eriten-physics`（2D 物理エンジン公式パッケージ）
- **対象**: `ErisScript/eriten-physics`（新規） | **フェーズ**: Phase 3 (`v0.1.0`) | **優先度**: P2
- **内容**: 純 ErisScript（値型 `struct`＋SIMD）または Box2D v3 FFI による 2D 剛体・コライダー・ジョイント・レイキャストライブラリを提供する。
- **完了条件**: 1,000 個以上の剛体が安定 60fps で動作するデモ同梱。

### #40 `wgpui-kit` リファレンスアプリ集
- **対象**: `ErisScript/wgpui-kit` | **フェーズ**: Phase 2 (`v0.5.0`) | **優先度**: P1
- **内容**: テーマ切替対応コンポーネントカタログ、Markdown ノートアプリ、簡易コードエディタ、システムモニタの 4 本の実用サンプルを公開する。
- **完了条件**: 実機キャプチャと手順を README・公式サイトへ掲載。

---

## 5. ツールチェーン・LSP・パッケージ・エディタ拡張（`#41`–`#50`）

### #41 `eris lsp` 高度化
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: Semantic Tokens・Inlay Hints（推論型・引数名）・Symbol Rename・Find All References・Code Actions（Quick Fix / 自動 import）を実装する。
- **完了条件**: VS Code と Zed の双方でリネーム・Quick Fix・型ヒントが快適に動作。

### #42 `eris doc` 自動ドキュメント生成
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: `///` / `/** */` ドキュメントコメントと公開シグネチャから Markdown / HTML API リファレンス・目次・検索 JSON を自動生成する。
- **完了条件**: `std:*` / `eris-wgpu` / `wgpui-kit` / `eriten` の公式サイト API 一覧を自動同期可能。

### #43 `eris new` / `eris init` プロジェクトスキャフォールド
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P1
- **内容**: `--template cli|lib|wasm|http|wgpui|eriten` で `eris.toml`・テスト・GitHub Actions CI 付きの初期構成を 1 コマンド生成する。
- **完了条件**: 全テンプレートが生成直後に `eris test` / `eris build` を通過。

### #44 `eris lint` 静的解析リンタ
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P1
- **内容**: 未使用変数/import・到達不能コード・不要な `unsafe` 範囲・命名規約・潜在的な RC 循環パターンを検出し、`--fix` 自動修正にも対応する。
- **完了条件**: CI・LSP・エディタ保存時チェックに統合可能。

### #45 `eris.lock` 決定論的ロックファイル & SemVer ソルバ
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: 推移的依存のバージョン範囲（`^1.2`, `>=0.3`）を PubGrub 互換ソルバで解決し、全 URL・SHA-256 を `eris.lock` に固定する。
- **完了条件**: `eris install -r --frozen` による再現可能ビルドを保証。

### #46 `eris publish` CLI & パッケージ署名（Sigstore/OIDC）
- **対象**: `ErisScript/erisscript`・`ErisScript/eris-registry` | **フェーズ**: Phase 2 (`v1.6.0`) | **優先度**: P1
- **内容**: tarball SHA-256 算出・マニフェスト検証・`eris-registry` 向け PR 下書き作成・OIDC 署名を CLI から一貫実行できるようにする。
- **完了条件**: 署名検証失敗時のインストール拒否（`--verify-sig`）まで動作。

### #47 VS Code / Open VSX 拡張の本格公開 & DAP 統合
- **対象**: `ErisScript/eris-editors` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: OIDC Trusted Publishing での定期公開（`sofiagros.erisscript`）、Test Explorer UI、デバッガ（DAP）、バンドル化（esbuild でファイル数削減）を実施する。
- **完了条件**: Visual Studio Marketplace / Open VSX 双方で常時最新版が自動配信。

### #48 Zed 公式登録 & 専用 `tree-sitter-erisscript` 文法
- **対象**: `ErisScript/eris-editors`・`ErisScript/tree-sitter-erisscript`（新規） | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P1
- **内容**: `zed-industries/extensions` への正式マージに加え、現行 `tsx` 流用から `struct` / `unsafe` / `atomic` / `T?` / JSX を完全理解する専用 Tree-sitter 文法へ移行する。
- **完了条件**: `zed: extensions` 検索からワンクリックインストール可能。

### #49 JetBrains / Helix / Emacs 公式サポート
- **対象**: `ErisScript/eris-editors` | **フェーズ**: Phase 3 (`v1.7.0`) | **優先度**: P2
- **内容**: `tree-sitter-erisscript` と `eris lsp` を活用した Helix / Emacs 向け設定と、JetBrains LSP4IJ プラグインを提供する。
- **完了条件**: 主要 7 エディタ（VS Code / Cursor 系 / Zed / Neovim / Helix / Emacs / JetBrains）で公式サポート。

### #50 ブラウザ実行 ErisScript Playground
- **対象**: `ErisScript/eris-playground`（新規）・`ErisScript.github.io` | **フェーズ**: Phase 3 (`v1.8.0`) | **優先度**: P1
- **内容**: Wasm 化した型チェッカ／インタプリタ／実行エンジンをブラウザに埋め込み、コード編集・共有 URL・ドキュメント内インタラクティブ実行を実現する。
- **完了条件**: サーバーコストゼロ（GitHub Pages 静的配信）でサンプル実行が可能。

---

## 6. エコシステム・基盤領域・コミュニティ・信頼性（`#51`–`#60`）

### #51 公式 Web フレームワーク `eris-web`
- **対象**: `ErisScript/eris-web`（新規） | **フェーズ**: Phase 3 (`v0.1.0`) | **優先度**: P1
- **内容**: 高速 Radix ルーティング・型安全ミドルウェア・SSR JSX（ゼロ VDOM 文字列生成）・OpenAPI 3.1 スキーマ自動出力を備えたフルスタックフレームワーク。
- **完了条件**: TechEmpower 風ベンチと認証付き API＋SSR アプリのサンプル同梱。

### #52 公式データベースドライバ群（`eris-pg` / `eris-mysql` / `eris-redis`）
- **対象**: `ErisScript/eris-db`（新規） | **フェーズ**: Phase 3 (`v0.1.0`) | **優先度**: P1
- **内容**: コネクションプール・プリペアドステートメント・トランザクション・型安全マイグレーションを備えた PostgreSQL / MySQL / Redis クライアントを提供する。
- **完了条件**: Docker CI での実 DB 結合テスト通過。

### #53 AI / ML 推論・エージェント基盤（`eris-onnx` / `eris-mcp`）
- **対象**: `ErisScript/eris-ai`（新規） | **フェーズ**: Phase 3 (`v0.1.0`) | **優先度**: P2
- **内容**: ONNX Runtime / llama.cpp C-FFI バインディングと、Model Context Protocol (MCP) サーバー/クライアント SDK を公式パッケージとして整備する。
- **完了条件**: 軽量ローカル推論と ErisScript 製 MCP サーバーの実動サンプル公開。

### #54 モバイルネイティブ（Android / iOS）アプリパッケージング
- **対象**: `ErisScript/erisscript`・`ErisScript/eriten` | **フェーズ**: Phase 4 (`v2.0.0`) | **優先度**: P1
- **内容**: `eris build --target android-apk` / `ios-ipa` による `wgpui-kit` / `eriten` アプリのネイティブパッケージング基盤を構築する。
- **完了条件**: Android 実機/エミュレータ上で `eriten` デモがネイティブ起動。

### #55 エッジ / サーバーレス公式デプロイアダプタ
- **対象**: `ErisScript/eris-edge`（新規） | **フェーズ**: Phase 3 (`v0.1.0`) | **優先度**: P2
- **内容**: Cloudflare Workers / Fastly Compute / Wasmtime 向けに `std:http` ハンドラを軽量 Wasm としてデプロイする公式テンプレート・アダプタ。
- **完了条件**: コールドスタート `< 5 ms`・バイナリ `< 200 KB` を達成。

### #56 組み込み / `no_std` フリースタンディングモード
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 4 (`v2.0.0`) | **優先度**: P2
- **内容**: C ランタイム／ヒープ確保を完全に切り離した `--no-std` モードを整備し、ARM Cortex-M / RISC-V / OS カーネル実験などに対応する。
- **完了条件**: `malloc` 非依存のベアメタルサンプルがビルド・QEMU 起動可能。

### #57 セキュリティ監査・継続ファジング基盤
- **対象**: `ErisScript/erisscript` | **フェーズ**: Phase 2 (`v1.5.0`) | **優先度**: P0
- **内容**: パーサ・型チェッカ・C ヘッダパーサ・`std:json`/`std:http`・RC ランタイムに対する LibFuzzer 継続実行と ASan/UBSan/TSan CI ジョブを常設する。
- **完了条件**: 24 時間相当のファジングでクラッシュ・リーク・データ競合ゼロ。

### #58 言語仕様書（Language Spec）正式策定 & Edition 制度
- **対象**: `ErisScript/spec`（新規） | **フェーズ**: Phase 4 (`v2.0.0`) | **優先度**: P0
- **内容**: 文法（EBNF）・型システム・メモリモデル・unsafe 契約・ABI を明文化した公式仕様書と、既存コードを壊さず進化する Edition 制度を導入する。
- **完了条件**: `eris.toml` の `edition = "2027"` 指定による後方互換移行パスを確立。

### #59 公式サイト（`ErisScript.github.io`）API リファレンス統合 & 全文検索
- **対象**: `ErisScript/ErisScript.github.io` | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P0
- **内容**: 全公式ライブラリ（`std:*`, `eris-wgpu`, `wgpui-kit`, `eriten`, `eris-editors`）の網羅的 API リファレンス・導入手順・最小サンプル・日英切替・横断検索（Cmd+K）を統合する。
- **完了条件**: 主要関数・型・オプションをブラウザ上で即座に検索・コピー可能。

### #60 コミュニティ運営基盤（RFC・テンプレート・自動化）
- **対象**: `ErisScript/.github`（新規） | **フェーズ**: Phase 1 (`v1.4.0`) | **優先度**: P1
- **内容**: 組織共通の Issue/PR テンプレート・RFC 議論リポジトリ・Good First Issue ラベル・行動規範（CoC）・セキュリティポリシー（`SECURITY.md`）・自動リリースノート生成を整備する。
- **完了条件**: 外部コントリビューターが 5 分で開発環境を構築し PR を提出可能。

---

## 実行順の優先指針

1. **即時着手（完了〜進行中）**: `#59` 公式サイト改修（**完了**）、`#31` `wgpui-kit` 移植、`#59` 各ライブラリ完全 API ドキュメント整備、`#47` / `#48` ストア公開。
2. **Phase 1 重点（`v1.4.x`）**: `#03` Tuple/分割代入、`#05` `enum`、`#07` `Result<T, E>`、`#13` BCE/SIMD、`#29` `std:test` 強化、`#32` / `#35` `eris-wgpu` 統一ウィンドウ＆全 OS プリビルド、`#41` `eris lsp` 高度化、`#42` `eris doc`、`#45` `eris.lock`。
3. **Phase 2〜4**: 増分ビルド・DWARF/DAP・HTTP/2+TLS・WASI Preview 2・`eris-web`/`eris-db`/`eris-ai`・正式仕様書 `v2.0.0`。
