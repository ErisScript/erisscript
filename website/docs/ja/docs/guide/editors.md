---
title: エディタサポート
description: VS Code 拡張と Zed 拡張、eris lsp による補完・ホバー・定義ジャンプ・フォーマット。
---

# エディタサポート

`eris lsp` は LSP 3.17 サーバー（stdio）です。VS Code 拡張と Zed 拡張が公式リポジトリに含まれています。

## VS Code

`editors/vscode/` に TextMate シンタックスハイライトと `eris lsp` クライアントが含まれています。

- ErisScript / C・Wasm FFI 型 / JSX UI 構文のシンタックスハイライト
- `eris lsp` によるライブ診断
- ホバーシグネチャ、定義ジャンプ、コンテキスト対応補完（`std:*`、JSX タグ・プロパティ、シンボル）
- `eris fmt` を使ったドキュメントフォーマット

```bash
cd editors/vscode
npm install
# VS Code で F5 を押して Extension Development Host を起動
# パッケージングする場合: npx @vscode/vsce package
```

設定項目:

- `eris.serverPath`（既定: `"eris"`）: `eris` 実行ファイルのパス
- `eris.serverArgs`（既定: `["lsp"]`）: 言語サーバーへ渡す引数

## Zed

`editors/zed/` の拡張は ErisScript 自身で書かれ、`zed:extension` WIT ワールド向けの Wasm Component にコンパイルされます。

- Tree-sitter シンタックスハイライト
- `eris lsp` 連携（`worktree.which("eris")` で `eris` を解決し、`eris lsp` を起動）
- `eris` が `PATH` にない場合はエラーメッセージを返します

```bash
cd editors/zed
ERIS=/path/to/eris bash build.sh
```

Zed の Extensions（`zed: extensions`）→ **Install Dev Extension** から `editors/zed` を選択します。

## その他のエディタ

Open VSX / Neovim 向け拡張は [ErisScript/eris-editors](https://github.com/ErisScript/eris-editors) で提供しています。

## フォーマット・チェック

```bash
eris fmt --write src/*.ers   # 整形して書き込み
eris fmt --check src/*.ers   # 差分の有無を確認
eris check src/main.ers      # 型チェックのみ
```
