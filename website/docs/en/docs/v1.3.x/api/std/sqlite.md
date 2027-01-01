---
title: "std:sqlite"
description: "Direct c:sqlite3.h SQLite database wrapper (--link sqlite3)"
---

# std:sqlite

<ApiModule id="sqlite" version="v1.3.x" />

## Usage

### Create, query, and close a database

`Database.open(path)` opens SQLite3. Use `exec` for schema/INSERT statements and `query` for `SqliteRow[]`. `SqliteRow.get(column)` returns the column value as a string or `null`. Build with `--link sqlite3`.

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

Build example: `eris build app.ers --release --link sqlite3 -o app`
