# ErisScript v1.x 互換性ポリシー

[English](compatibility.en.md) | 日本語

## 1. 互換性保証の範囲（`v1.x`）

`v1.x` 系列では、以下について後方互換性を維持します。

- 言語構文（JavaScript 準拠の表面構文・TS 形式の型注釈・`T?` / `?.` / `??` / `??=`・`struct`）
- 公開標準ライブラリ（`std:*`）のエクスポートされた関数・クラス・メソッド・型・定数のシグネチャ
- `eris.toml` / `eris.lock` の必須フィールド形式
- 公開 CLI サブコマンド（`check`, `build`, `run`, `test`, `fmt`, `lint`, `doc`, `derive`, `pkg`, `install`, `update`, `cache`, `lsp`, `dap`）

以下は保証対象外（実験的・内部実装）とします。

- `selfhost/` 内部モジュール API および MIR / 内部 IR 形式
- `ERIS_*` デバッグ／検証用環境変数
- 実験的フラグ（リリースノートに明記されたもの）

## 2. バージョニングと非推奨化手順

- **パッチ（`v1.x.Y`）**: バグ修正・性能改善・セキュリティ修正・ドキュメント更新（破壊的変更なし）
- **マイナー（`v1.X.0`）**: 後方互換な新機能・新 `std:*` モジュール・非推奨警告の追加
- **メジャー（`v2.0.0`）**: 破壊的変更（最低 1 マイナーバージョン以上の非推奨期間・移行ガイドを添付）

## 3. 再現ビルド保証（`eris.lock`）

- レジストリ依存は `eris.lock` に正確なバージョンと SHA-256 を記録し、展開前に検証する
- `eris build` / `eris check` 実行時は、`scripts/check_ecosystem_versions.py` で主要エコシステムパッケージの整合性を確認できる
- 公開 `std:*` API の意図しない削除・破壊は `scripts/check_std_api_diff.py` で PR 差分チェックを行う

## 4. 更新ガイドテンプレート

マイナー更新（例: `v1.x` → `v1.y`）時の確認項目:

1. `eris --version` が想定バージョンを返すこと
2. `eris pkg resolve` / `eris.lock` の SHA-256 検証が通ること
3. `eris test` が通過すること
4. 非推奨警告がある場合は次マイナーまでに対応計画を記録すること
