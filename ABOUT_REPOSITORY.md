# [ErisScript](https://github.com/ErisScript/erisscript)のフォークです。

## マージ方法

`origin`リモートがGitHubである前提です。

```sh
# リモートを追加
# Warn: 日本国外及び一部のデータセンターからのアクセスを規制しています。VPNなどを解除して実行してください。
git remote add last2014-forgejo https://forgejo.last2014.com/last2014/erisscript.git

# forgejo.last2014.comのmainをローカルのlast2014-mainとして取得
git fetch last2014-forgejo main:last2014-main

# ABOUT_REPOSITORY.md(このファイル)を削除
rm ./ABOUT_REPOSITORY.md

# GitHubのローカルmainブランチに切り替えて最新化
git switch main
git pull origin main

# 取得したローカルのlast2014-forkedをマージ
git merge --no-ff last2014-main

# GitHubへプッシュ
git push origin main

# 後片付け
# Warn: 残す場合はABOUT_REPOSITORY.mdを復旧してください
git remote remove last2014-forgejo
git branch -d last2014-main
```

## 変更内容

### コミット`9c3281f3f5fb2a695a72afc07d739eb878803680`
- `.gitignore`に`*.wasm`を追加
  - `editors/zed/extention.wasm`を生成するとGitに監視されてしまうため
  - 他に影響のあるファイルを確認しましたが存在しませんでした

### コミット`09f0e7e367a55be8fbb50f388ebb13ee067a97f9`
- READMEのライセンス表記の誤字を修正し、ライセンス表記を改善
  - https://www.apache.org/licenses/LICENSE-2.0#apply にある通り`Apache License, Version 2.0`の表記が推奨されているため
  - ライセンス上の必須項目ではないため`Apache 2.0`のみでも可能

### コミット`244013a8c51f6c2c3deda22e11931595913fefee`
- このファイルにマージ方法を追加

### コミット`9099e3272d85ebcbe3143416676dd3b726a360d0`
- Zedの拡張機能でハイライトが効くように
  - 再ビルドは不要です
  - AIによるとLSPはRustじゃないとできないらしい(editors/zed/README.mdに記載済み)
