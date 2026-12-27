# コード例: wgpu 風ライブラリで作る Discord 風アプリ

前提:
- `gpu` は wgpu を JS の書き方で包んだライブラリ（この言語用に作ったもの、npm ではない）
- `ui` は gpu の上に作った UI ライブラリ。ボタンやテキスト入力は四角と文字の描画でできている
- 通信は `std:net` の WebSocket、データの形は全部型で決まる（`any` は無い）

```js
import { Window, Event } from "gpu"
import { Device, Color } from "gpu"
import { Ui, Rect, TextStyle } from "ui"
import { WebSocket } from "std:net"
import { JSON } from "std:json"

// ---------- データの形（全部型で決まる） ----------

interface User {
  id: int64
  name: string
  online: boolean
}

interface Channel {
  id: int64
  name: string
  topic: string
}

interface Message {
  id: int64
  channelId: int64
  author: User
  text: string
  sentAt: int64        // UNIX時刻（ミリ秒）
}

// サーバーから来るイベントは種類ごとに型が違う
type ServerEvent =
  | { kind: "message", message: Message }
  | { kind: "userJoined", user: User }
  | { kind: "userLeft", userId: int64 }

// ---------- アプリ本体 ----------

class App {
  window: Window
  ui: Ui
  socket: WebSocket
  me: User
  channels: Channel[] = []
  messages: Message[] = []
  currentChannel: Channel? = null
  input: string = ""
  scrollY: number = 0     // number = float64、そのまま使える

  constructor(window: Window, me: User, socket: WebSocket) {
    this.window = window
    this.ui = new Ui(window)
    this.me = me
    this.socket = socket
  }

  // チャンネルを開く: 履歴を取って、表示を切り替える
  async openChannel(channel: Channel) {
    this.currentChannel = channel
    this.messages = await this.fetchHistory(channel.id)
    this.scrollY = 0
  }

  async fetchHistory(channelId: int): Promise<Message[]> {
    const res = await fetch(`https://api.example.com/channels/${channelId}/messages`)
    const text = await res.text()
    return JSON.parse<Message[]>(text)   // 型を指定して読む。形が違えば例外
  }

  sendMessage() {
    const channel = this.currentChannel
    if (channel === null || this.input === "") return

    const msg: Message = {
      id: 0,
      channelId: channel.id,
      author: this.me,
      text: this.input,
      sentAt: Date.now(),
    }
    this.socket.send(JSON.stringify(msg))
    this.input = ""
  }

  onServerEvent(event: ServerEvent) {
    switch (event.kind) {
      case "message":
        // 今開いているチャンネルの発言だけ一覧に足す
        if (this.currentChannel !== null &&
            event.message.channelId === this.currentChannel.id) {
          this.messages.push(event.message)
        }
        break
      case "userJoined":
        console.log(`${event.user.name} が参加しました`)
        break
      case "userLeft":
        console.log(`user ${event.userId} が退出しました`)
        break
    }
  }

  // ---------- 描画（全部 gpu で描く） ----------

  draw() {
    const ui = this.ui
    const width: float64 = this.window.width
    const height: float64 = this.window.height

    // 背景
    ui.rect(new Rect(0, 0, width, height), Color.rgb(0.12, 0.13, 0.16))

    // 左: チャンネル一覧
    ui.rect(new Rect(0, 0, 240, height), Color.rgb(0.16, 0.17, 0.21))
    let y: number = 16
    for (const ch of this.channels) {
      const selected = this.currentChannel !== null && ch.id === this.currentChannel.id
      if (selected) {
        ui.rect(new Rect(8, y - 4, 224, 28), Color.rgb(0.25, 0.26, 0.32))
      }
      ui.text(`# ${ch.name}`, 16, y, new TextStyle(16, Color.white()))
      y += 32
    }

    // 中央: メッセージ一覧
    let my: number = height - 120
    for (let i = this.messages.length - 1; i >= 0; i--) {
      const m = this.messages[i]
      ui.text(m.author.name, 264, my, new TextStyle(14, Color.rgb(0.9, 0.9, 0.9)))
      ui.text(m.text, 264, my + 20, new TextStyle(14, Color.rgb(0.8, 0.8, 0.8)))
      my -= 52
      if (my < 40) break
    }

    // 下: 入力欄
    ui.rect(new Rect(256, height - 64, width - 272, 48), Color.rgb(0.22, 0.23, 0.28))
    ui.text(this.input === "" ? "メッセージを入力" : this.input,
            272, height - 48, new TextStyle(15, Color.white()))
  }

  onKey(event: Event) {
    if (event.kind === "char") {
      this.input += event.char
    } else if (event.kind === "backspace") {
      this.input = this.input.slice(0, -1)
    } else if (event.kind === "enter") {
      this.sendMessage()
    }
  }

  onClick(x: number, y: number) {
    // チャンネル一覧の行クリックで切り替え
    const index: int64 = Math.floor(y / 32)
    if (x < 240 && index >= 0 && index < this.channels.length) {
      const ch = this.channels[Number(index)]
      this.openChannel(ch)   // async は待たずに走らせる（fire-and-forget）
    }
  }
}

// ---------- 起動 ----------

export async function main() {
  const window = await Window.create("Chat", 1280, 800)
  const device = await Device.request(window)   // gpu の初期化

  const me: User = { id: 1, name: "Sofia", online: true }
  const socket = await WebSocket.connect("wss://api.example.com/ws")
  const app = new App(window, me, socket)

  app.channels = [
    { id: 10, name: "general", topic: "雑談" },
    { id: 11, name: "dev", topic: "開発" },
  ]
  await app.openChannel(app.channels[0])

  socket.onMessage = (text: string) => {
    try {
      const event = JSON.parse<ServerEvent>(text)
      app.onServerEvent(event)
    } catch (e) {
      console.log(`受信データが不正です: ${e.message}`)
    }
  }

  // メインループ: イベントを処理して、毎フレーム描く
  while (window.isOpen) {
    for (const event of window.pollEvents()) {
      if (event.kind === "key") app.onKey(event)
      if (event.kind === "click") app.onClick(event.x, event.y)
      if (event.kind === "close") window.close()
    }

    const frame = device.beginFrame()   // wgpu の描画開始に相当
    app.draw()
    frame.present()                      // 画面へ出す
  }

  socket.close()
}
```

## 読みどころ

- **見た目は普通の JS / TS**: `class`、アロー関数、テンプレート文字列、`async / await`、`switch`、分割代入の代わりの型付きオブジェクトリテラル。そのまま読める
- **型は実在する**: `int64` と `int` と `number`（=`float64`）を同じコードに混ぜて書いているが、全部コンパイル時に確定する。`any` はどこにも無い
- **無いかもしれない値は `Channel?`**: `null` チェックを書いた所だけ中身を使える
- **JSON は型を指定して読む**: `JSON.parse<Message[]>(text)`。型なしで受け取る書き方は無い
- **描画は全部 GPU**: ウィンドウも文字も四角も `gpu` / `ui` ライブラリ経由で描画パスに乗る。DOM もブラウザも無い
- **メインループはゲームと同じ形**: イベント処理 → 描画 → present、を自分で回す
