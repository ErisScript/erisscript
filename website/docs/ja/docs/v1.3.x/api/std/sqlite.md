---
title: "std:sqlite"
description: "c:sqlite3.h 直接バインディングの SQLite ラッパー（--link sqlite3）"
---

# std:sqlite

<ApiModule id="sqlite" version="v1.3.x" />

## 使い方

### データベースの作成・クエリ・クローズ

`Database.open(path)` は SQLite3 を開きます。`exec` でスキーマ変更や INSERT、`query` で `SqliteRow[]` を取得します。`SqliteRow.get(column)` は列値（文字列）または `null` を返します。ビルド時は `--link sqlite3` が必要です。

```ers
import { Database } from "std:sqlite";

const db = Database.open("/tmp/eris_demo.sqlite");

try {
  db.exec("CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, name TEXT)");
  db.exec("INSERT INTO users (name) VALUES ('Sofia')");
  db.exec("INSERT INTO users (name) VALUES ('Eris')");

  const rows = db.query("SELECT id, name FROM users ORDER BY id");
  for (const row of rows) {
    console.log(row.get("id"), row.get("name"));
  }
} catch (e) {
  console.log("sqlite error:", db.lastError(), e.message);
} finally {
  db.close();
}
```

ビルド例: `eris build app.ers --release --link sqlite3 -o app`
