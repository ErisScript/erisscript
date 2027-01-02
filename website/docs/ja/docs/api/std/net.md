---
title: "std:net"
description: "クロスプラットフォーム TCP/UDP ソケット（POSIX + Win32）"
---

# std:net

<ApiModule id="net" version="v1.5.x" />

## 使い方

### TCP サーバー（bind / accept / readString）

`TcpListener.bind(host, port)` で待ち受けます。ポート `0` を指定すると OS が空きポートを選び、`localPort()` で取得できます。`accept()` は接続を待って `TcpStream` を返します。

```ers
import { TcpListener, TcpStream } from "std:net";

const listener = TcpListener.bind("127.0.0.1", 8080);
console.log("listening on", listener.localPort());

while (true) {
  const conn: TcpStream = listener.accept();
  try {
    const line = conn.readString(1024);
    console.log("received:", line);
    conn.writeString("pong\n");
  } finally {
    conn.close();
  }
}
```

### TCP クライアント

`TcpStream.connect(host, port)` で接続し、`writeString` / `readString` でテキストを送受信します。`readAll()` は EOF まで読み取ります。

```ers
import { TcpStream } from "std:net";

const stream = TcpStream.connect("127.0.0.1", 8080);
try {
  stream.writeString("ping\n");
  console.log(stream.readString(1024)); // pong
} finally {
  stream.close();
}
```

### UDP ソケット

`UdpSocket.bind` でソケットを作り、`sendTo(host, port, bytes)` と `recvFrom(maxBytes)` でデータグラムを送受信します。

```ers
import { UdpSocket } from "std:net";

const server = UdpSocket.bind("127.0.0.1", 0);
const port = server.localPort();
const client = UdpSocket.bind("127.0.0.1", 0);

client.sendTo("127.0.0.1", port, [104, 105]); // "hi"
const got = server.recvFrom(64);
console.log(got.length); // 2

client.close();
server.close();
```
