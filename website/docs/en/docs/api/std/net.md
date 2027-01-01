---
title: "std:net"
description: "Cross-platform TCP and UDP sockets (POSIX + Win32)"
---

# std:net

<ApiModule id="net" version="v1.4.x" />

## Usage

### TCP server (bind / accept / readString)

Bind with `TcpListener.bind(host, port)`. Port `0` asks the OS to pick a free port available from `localPort()`. `accept()` waits for a connection and returns a `TcpStream`.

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

### TCP client

Connect with `TcpStream.connect(host, port)`, then exchange text with `writeString` / `readString` (or `readAll()` until EOF).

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

### UDP sockets

Create a socket with `UdpSocket.bind`, then send and receive datagrams with `sendTo(host, port, bytes)` and `recvFrom(maxBytes)`.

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
