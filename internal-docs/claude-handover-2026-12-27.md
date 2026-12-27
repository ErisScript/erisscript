# ErisScript 改修引き継ぎ資料

担当AI向け・2026年12月27日作成

## 目的と現状

最優先の目的は、forループの変数をクロージャで参照したときの不具合2件を直し、再発を防ぐことです。セルフホストの続行はその後にします。

- リポジトリ: https://github.com/sofia-gros/erisscript
- 確認したコミット: `c677f38503f4879ce67cd357afb87f2ae9e7c166`
- 概要: JS風の構文を持つ静的型付け言語。LLVM 18で機械語にAOTコンパイルする
- 進捗: 字句解析器と構文解析器は `selfhost/` に移植済み

| 主なファイル | 行数 |
| --- | --: |
| `compiler/crates/eris-codegen/src/lib.rs` | 16,448 |
| `compiler/crates/eris-checker/src/lib.rs` | 9,775 |
| `compiler/crates/eris-mir/src/lower.rs` | 7,836 |
| `runtime/src/lib.rs` | 6,136 |

## 検証環境と結果

Ubuntu 24、CPU 1コア、Rust 1.85、LLVM 18で、コンパイラをreleaseビルドして確認しました。

```sh
export LLVM_SYS_181_PREFIX=/usr/lib/llvm-18
(cd compiler && cargo build --release)
(cd runtime && cargo build --release && cargo build)
compiler/target/release/eris run file.ers
```

`tests/cases/*.ers` は66件中65件が成功しました。`tests/run_tests.sh` 全体（fixturesなど）は実行していません。`ld.lld` がない環境だったため、リンクは `cc` に切り替わりました。

## 不具合1: for文の変数を参照すると内部エラー（最優先）

```js
const a = [1,2,3,4];
for (let i = 0; i < 3; i++) { console.log(a.filter(x => x > i)); }
```

- 実際: ` error [E4000]: internal: captured variable  `i`  is not boxed `
- 期待: コンパイルが通り、`[2,3,4]`、`[3,4]`、`[4]` に相当する出力になる
- クロージャを配列に保存する場合 `fs.push(() => i)` も同じエラー
- 回避策: ループ内で `const j = i;` として `j` を参照する
- 調査の起点: `eris-codegen/src/lib.rs` の15782行付近がエラーの発生箇所。原因は未特定で、前段（checkerやMIR lowering）のキャプチャ解析も確認する

## 不具合2: for-ofのクロージャが誤った値を返す（最優先）

```js
const fs: (() => int)[] = [];
for (const i of [0,1,2]) { fs.push(() => i); }
console.log(fs.map(f => f()));
```

- 実際: `[ 2, 2, 2 ]`
- 期待（JSの動作）: `[ 0, 1, 2 ]`
- エラーが出ずに結果が間違うため、危険です
- 推測: 反復ごとに新しい束縛が作られていない

参考として、ループの外で `let i` を宣言した `while` で `[3,3,3]` になるのは、JSと同じで正しい動作です。

## 不具合3: テスト1件の失敗

`tests/cases/math_surface.ers` の出力の1行が、期待値 `0 5 3 3 3` に対して `0 5 3.0000000000000004 3 3` になりました。環境の数学ライブラリの差か、実装の問題かは未確認です。該当する式を特定してから判断してください。

## 未検証の項目: 並列の安全性

検証機は1コアだったため、複数コアでの安全性は確認できていません。共有変数の加算や「`stock > 0` なら減らす」処理は正しい結果でしたが、安全の根拠にはなりません。

4コア以上で次を20回以上実行し、毎回 `0 1000` になるか確認してください。

```js
let stock = 1000; let sold = 0;
async function buy(): int {
  for (let i = 0; i < 100000; i++) {
    if (stock > 0) { stock--; sold++; }
  }
  return 0;
}
await Promise.all([buy(), buy(), buy(), buy()]);
console.log(stock, sold);
```

値がずれた場合は、仕様（どの範囲を保護するか）を持ち主に確認してから直してください。

## 進め方

1. **再現テストを先に追加する。** 不具合1と2を `tests/cases/` に `.ers` と `.expected` の組で追加し、失敗することを確認する。
2. **原因を調べて直す。** `for`、`for-of`、`for-in`（対応していれば）の束縛の扱いをそろえる。`const j = i` を自動挿入するだけの対処の場合は、クロージャが本体内で `i` を変更するケースも確認する。
3. **組み合わせテストを増やす。** ループ×クロージャに、`break`、`continue`、`try-catch`、`async`、ネストしたループ、文字列やクラスの値を掛け合わせる。
4. **数学テストと並列テストを確認する。**
5. **JSとの違いを文書化する。** 例: `7/2` は `3`、`[10,9,1].sort()` は `[1,9,10]`。
6. **その後にセルフホストを再開する。** 巨大ファイルの分割は、不具合修正とは別のコミットにする。

## 完了条件

- 上の再現コードがすべて期待どおりの出力になる
- debugとreleaseの両方で `tests/cases` が成功する
- `tests/run_tests.sh` と `selfhost/` の差分検証スクリプトに新しい失敗がない
- 直せなかった項目や未検証の項目を、理由とともに報告する

## 守ること

- テストの期待値を、実装の出力に合わせて書き換えない
- 言語仕様を変える判断は、持ち主に確認する
- 1つの不具合につき1コミットにする
