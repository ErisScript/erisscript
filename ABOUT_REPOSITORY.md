# [ErisScript](https://github.com/ErisScript/erisscript)のフォークです。

## 変更内容

### コミット`9c3281f3f5fb2a695a72afc07d739eb878803680`
- `.gitignore`に`*.wasm`を追加
  - `editors/zed/extention.wasm`を生成するとGitに監視されてしまうため
  - 他に影響のあるファイルを確認しましたが存在しませんでした

### コミット`09f0e7e367a55be8fbb50f388ebb13ee067a97f9`
- READMEのライセンス表記の誤字を修正し、ライセンス表記を改善
  - https://www.apache.org/licenses/LICENSE-2.0#apply にある通り`Apache License, Version 2.0`の表記が推奨されているため
  - ライセンス上の必須項目ではないため`Apache 2.0`のみでも可能
