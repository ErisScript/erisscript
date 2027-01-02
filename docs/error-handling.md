# エラー処理・ジェネリクス・`eris derive` 設計指針

[English](error-handling.en.md) | 日本語

## 1. エラー表現の使い分け

ErisScript の中核のエラー表現は `T?` と `throw` / `try`-`catch` です。`std:result` は境界で失敗理由を値として保持したい場合に使用します。

| パターン | 推奨用途 | 例 |
| --- | --- | --- |
| `T?`（`?.` / `??` / `??=`） | 「値がない」ことが正常系の一部 | `canonicalize(path): string?`、マップ検索 |
| `throw` / `try`-`catch` | 回復不能・上位へ伝播すべき異常 | ファイル読込失敗、不正プロトコル、検証エラー |
| `std:result`（`Result` ヘルパー） | 値としてエラーを収集・遅延処理したい境界 | バッチ検証、パーサ出力の集約 |

## 2. 境界変換の原則

- 公開 API は理由のない暗黙フォールバック（空文字列や `-1` の返却）を避け、原則 `T?` または `throw new Error(...)` を使う
- 型推論できない箇所は `any` に逃げず、明示的に `: Type` を書く

## 3. `eris derive` と定型コード削減

値構造体（`struct`）やデータモデルの定型コード（比較・整形・変換等）は `eris derive` で生成し、手書き重複を減らす。

## 4. 関連

- `docs/compatibility.md`: `v1.x` 互換性ポリシー
- `scripts/check_std_api_diff.py`: 公開 `std:*` API 差分チェック
