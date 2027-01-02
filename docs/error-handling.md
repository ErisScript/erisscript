# エラー処理・ジェネリクス・`eris derive` 設計指針

[English](error-handling.en.md) | 日本語

## 1. エラー表現の使い分け（3 原則）

ErisScript の中核のエラー表現は `T?` と `throw` / `try`-`catch` です。回復不能なバグはランタイム `panic` で停止します。`std:result` は境界で失敗理由を値として保持したい場合に使用します。

| 原則 / パターン | 推奨用途 | 例 |
| --- | --- | --- |
| 値なし: `T?`（`?.` / `??` / `??=`） | 「値がない」ことが正常系の一部 | `canonicalize(path): string?`、マップ検索 |
| 回復可能な失敗: `throw` / `try`-`catch` または `std:result` | 呼び出し元が対処する失敗。値として集約したい境界・C/Wasm 境界では `std:result` 推奨 | ファイル読込失敗、不正プロトコル、バッチ検証 |
| 回復不能なバグ: `panic` | 契約違反・致命的状態（即停止） | 整数オーバーフロー、範囲外アクセス、スタックオーバーフロー |

## 2. 境界変換の原則（C ABI / Wasm 含む）

- 公開 API は理由のない暗黙フォールバック（空文字列や `-1` の返却）を避け、原則 `T?` または `throw new Error(...)` を使う
- **C ABI / Wasm 境界は例外（`throw`）で跨がない**。境界関数では `T?` または `std:result` / ステータス値へ変換して返す
- 型推論できない箇所は `any` に逃げず、明示的に `: Type` を書く

## 3. `class` / `struct` / `interface` / `type` と可変性ルール

| キーワード | 役割 | メモリ・受け渡し | `const` 束縛時の挙動 |
| --- | --- | --- | --- |
| `class` | データ＋メソッドを持つ参照型 | ヒープ / RC（共有参照） | 再代入のみ禁止（`obj.x = 2` は可） |
| `struct` | POD / C ABI 互換の値型（数値・`bool`・`char32`・`ptr<T>`・`cstr`・他 `struct` のみ） | 値そのもの（コピー渡し） | **直接フィールド書き換えも禁止**（`p.x = 3` はエラー。変更するなら `let p: Vec2`） |
| `interface` | メソッド契約・データ形状型（JSON 等） | 契約 / 構造型 | 実装側（`class` 等）の規則に従う |
| `type` | 型エイリアス・ユニオン・関数型 | 別名 | 実体型の規則に従う |

- `const arr: Vec2[] = [...]; arr[0].x = 42;` のような参照コンテナ経由の要素変更は許可されます。
- 複数箇所で同じ状態を共有して書き換える場合は `struct` ではなく `class` を使います。

## 4. `eris derive` と定型コード削減

値構造体（`struct`）やデータモデルの定型コード（`Eq`, `Clone`, `Debug`, `Hash`, `Json`, `Default`）は `eris derive` で生成し、手書き重複を減らす。

## 5. 関連

- `docs/compatibility.md`: `v1.x` 互換性ポリシー
- `scripts/check_std_api_diff.py`: 公開 `std:*` API 差分チェック
