import { EcosystemApi, l } from './api-types.ts'

export const ECOSYSTEM_APIS: EcosystemApi[] = [
  {
    id: 'eris-wgpu',
    title: 'eris-wgpu',
    version: '0.3.0',
    repo: 'https://github.com/ErisScript/eris-wgpu',
    summary: l(
      'ErisScript 向け wgpu-native（WebGPU）2D GPU 描画ライブラリ。事前コンパイル済みブリッジを同梱しており、C コンパイラ不要で利用できます。',
      'Reusable wgpu-native (WebGPU) 2D GPU renderer for ErisScript with precompiled bridge archives — zero C compiler required.',
    ),
    install: l(
      'eris install eris-wgpu\nWGPU_PKG_DIR="${ERIS_HOME:-$HOME/.eris}/store/registry/eris-wgpu-0.3.0"\nbash "$WGPU_PKG_DIR/scripts/fetch-prebuilt.sh"',
      'eris install eris-wgpu\nWGPU_PKG_DIR="${ERIS_HOME:-$HOME/.eris}/store/registry/eris-wgpu-0.3.0"\nbash "$WGPU_PKG_DIR/scripts/fetch-prebuilt.sh"',
    ),
    example: 'wgpu-min.ers',
    exampleLabel: l('最小サンプル', 'Minimal example'),
    groups: [
      {
        title: l('定数', 'Constants'),
        items: [
          { name: 'ERIS_WGPU_VERSION', sig: 'ERIS_WGPU_VERSION', d: l('ライブラリバージョン文字列（"0.3.0"）', 'Library version string') },
          { name: 'WGPU_BLEND_*', sig: 'WGPU_BLEND_* (13 modes)', d: l('Ebiten 互換 Porter-Duff 合成モード（SOURCE_OVER..MULTIPLY）', '13 Ebiten-compatible Porter-Duff / blend modes') },
          { name: 'WGPU_FILTER_*', sig: 'WGPU_FILTER_NEAREST / LINEAR', d: l('最近傍／バイリニア補間', 'Nearest / bilinear sampling filters') },
          { name: 'WGPU_ADDRESS_*', sig: 'WGPU_ADDRESS_CLAMP_TO_ZERO / REPEAT / CLAMP_TO_EDGE', d: l('テクスチャ境界アドレッシング', 'Texture addressing modes') },
          { name: 'WGPU_EVENT_*', sig: 'WGPU_EVENT_* (8 kinds)', d: l('KEY_DOWN/UP, MOUSE_MOVE/DOWN/UP, WHEEL, RESIZE, CHAR', 'OS window event type codes') },
        ],
      },
      {
        title: l('ライフサイクル', 'Lifecycle'),
        items: [
          { name: 'wgpuInit', sig: 'wgpuInit() / wgpuShutdown() / wgpuIsInitialized()', d: l('WebGPU デバイス初期化／解放／状態確認', 'Initialize, shut down, and query status') },
          { name: 'wgpuPrintAdapter', sig: 'wgpuPrintAdapter() / wgpuAdapterInfo(): string', d: l('GPU アダプタ情報の表示／取得', 'Print or query GPU adapter info') },
          { name: 'wgpuFlush', sig: 'wgpuFlush() / wgpuLastError(): string', d: l('バッチ描画フラッシュ／直近エラー取得', 'Flush queued draws / read the last error') },
          { name: 'wgpuDrawCallCount', sig: 'wgpuDrawCallCount() / wgpuResetDrawCallCount()', d: l('ドローコール計測／リセット', 'Read or reset the draw-call counter') },
        ],
      },
      {
        title: 'Surface',
        items: [
          { name: 'newSurface', sig: 'newSurface(width: int, height: int): Surface', d: l('GPU テクスチャ兼レンダーターゲットを作成', 'Create a GPU texture and render target') },
          { name: 'Surface.size', sig: 'Surface.width() / height() / dispose()', d: l('寸法取得／リソース解放', 'Dimensions and disposal') },
          { name: 'Surface.clear', sig: 'clear(r, g, b, a)', d: l('0.0–1.0 RGBA でクリア', 'Clear with linear RGBA') },
          { name: 'Surface.setPixel', sig: 'setPixel(x, y, r, g, b, a) / upload()', d: l('CPU ステージング更新＆GPU 転送', 'Set a CPU pixel and upload to GPU') },
          { name: 'Surface.drawSurface', sig: 'drawSurface(src, sx..sh, m00..m12, cr..ca, blend, filter)', d: l('アフィン変換付きテクスチャ転送', 'Affine-transformed quad blit') },
          { name: 'Surface.drawRectShader', sig: 'drawRectShader(shader, w, h, s0, s1, m00..m12, blend, filter)', d: l('カスタム WGSL シェーダ矩形描画', 'Draw a rect with a custom WGSL shader') },
          { name: 'Surface.primitives', sig: 'drawRect / drawCircle / drawLine / drawText', d: l('SDF 角丸矩形・円・線・5×7 テキスト描画', 'SDF primitives and 5×7 bitmap text') },
          { name: 'Surface.readRgba', sig: 'readRgba(): uint8[]', d: l('RGBA8 ピクセル読み戻し', 'Read back an RGBA8 buffer') },
        ],
      },
      {
        title: l('シェーダ・低レベル API', 'Shaders & low-level API'),
        items: [
          { name: 'newWgpuShader', sig: 'newWgpuShader(wgslBody) / setVec4(slot, x..w) / dispose()', d: l('WGSL フラグメントのコンパイル・uniform 更新・破棄', 'Compile a WGSL fragment, set uniforms, dispose') },
          { name: 'wgpuColorM*', sig: 'wgpuColorMReset() / wgpuColorMSetRow(row, c0..c4)', d: l('5×4 カラー行列設定', 'Set the global 5×4 color matrix') },
          { name: 'wgpuTexture*', sig: 'wgpuTextureCreate / Destroy / Width / Height / Clear / SetPixel / Upload / ReadRgba', d: l('生テクスチャ ID 操作群', 'Raw texture ID management') },
          { name: 'wgpuDrawTexturedQuad*', sig: 'wgpuDrawTexturedQuad / wgpuDrawTexturedQuadColorM', d: l('バッチ矩形描画（通常／ColorM）', 'Batched quad draws (plain / ColorM)') },
          { name: 'wgpuTri*', sig: 'wgpuTriBegin / wgpuTriVertex / wgpuTriIndex / wgpuTriDraw', d: l('インデックス付き三角形メッシュ描画', 'Indexed 2D triangle mesh pipeline') },
          { name: 'wgpuShader*', sig: 'wgpuShaderCreate / Destroy / SetVec4 / wgpuDrawRectShader[4] / wgpuDrawTrianglesShader[4]', d: l('最大 4 テクスチャスロットのシェーダ描画', 'Up to 4-texture shader draws') },
        ],
      },
      {
        title: l('ウィンドウ', 'Window'),
        items: [
          { name: 'wgpuWindowOpen', sig: 'wgpuWindowOpen(title, w, h, resizable) / Close / IsOpen', d: l('OS ウィンドウ・スワップチェーン管理', 'OS window & swapchain lifecycle') },
          { name: 'wgpuWindowSet*', sig: 'wgpuWindowSetTitle / SetSize / Width / Height', d: l('ウィンドウタイトル・寸法変更／取得', 'Window title and dimensions') },
          { name: 'wgpuWindowPoll', sig: 'wgpuWindowPoll() / EventCount / EventType / EventA / EventB / Present', d: l('イベントポンプ＆フレーム表示', 'Event polling and frame present') },
        ],
      },
    ],
  },
  {
    id: 'wgpui-kit',
    title: 'wgpui-kit',
    version: '0.1.0',
    repo: 'https://github.com/ErisScript/wgpui-kit',
    summary: l(
      'eris-wgpu 基盤上のハイブリッド即時／保持型 GPU UI ツールキット。Neutral Zinc shadcn テーマと 30+ コンポーネントを JSX／チェーンメソッド両対応で提供します。',
      'Hybrid immediate/retained GPU UI toolkit built on eris-wgpu with Neutral Zinc shadcn themes and 30+ components for both JSX and chained methods.',
    ),
    install: l(
      '[dependencies]\nwgpui-kit = "0.1.0"\neris-wgpu = "0.3.0"',
      '[dependencies]\nwgpui-kit = "0.1.0"\neris-wgpu = "0.3.0"',
    ),
    example: 'wgpui.txt',
    exampleLabel: l('最小サンプル（JSX & PNG キャプチャ）', 'Minimal example (JSX & PNG capture)'),
    groups: [
      {
        title: l('色', 'Color'),
        items: [
          { name: 'Rgba', sig: 'Rgba (withAlpha, blend, lighten, darken, toHex)', d: l('0.0–1.0 RGBA 色値クラス', 'RGBA color type with helpers') },
          { name: 'color factories', sig: 'rgba / rgb / rgba255 / hexColor / hsla', d: l('各色空間からのコンストラクタ', 'Color factories (float, byte, hex, hsl)') },
          { name: 'color constants', sig: 'colorTransparent / colorWhite / colorBlack', d: l('定番色ショートカット', 'Common color shortcuts') },
        ],
      },
      {
        title: l('テーマ', 'Theme'),
        items: [
          { name: 'theme constants', sig: 'THEME_LIGHT / THEME_DARK / SIZE_XS..SIZE_LG', d: l('テーマ・サイズ定数', 'Theme mode & size tokens') },
          { name: 'ThemeColor / Theme', sig: 'ThemeColor / Theme / themeLight / themeDark', d: l('shadcn Neutral Zinc トークン定義', 'Neutral Zinc theme definitions') },
          { name: 'theme state', sig: 'activeTheme / setTheme / setThemeMode', d: l('グローバルアクティブテーマ操作', 'Get/set the active theme globally') },
        ],
      },
      {
        title: l('状態管理', 'State'),
        items: [
          { name: 'Entity<T>', sig: 'Entity<T> / createEntity<T>(initial)', d: l('保持型リアクティブ状態（read/set/update/observe/notify）', 'Retained reactive entity handle') },
          { name: 'FocusHandle / FocusManager', sig: 'FocusHandle / FocusManager', d: l('フォーカス順序・Tab 移動管理', 'Keyboard focus order and Tab navigation') },
          { name: 'ActionRegistry', sig: 'ActionRegistry', d: l('キーバインド＆アクション配送', 'Keybindings and action dispatch') },
          { name: 'InputState', sig: 'InputState', d: l('テキスト入力値・カーソル・挿入／削除状態', 'Editable text input state') },
          { name: 'ListState', sig: 'ListState', d: l('10 万行対応仮想リストの可視範囲計算', 'Virtualized list scroll state for 100k rows') },
          { name: 'TabState / Toast*', sig: 'TabState / ToastItem / ToastQueue', d: l('タブ選択状態／通知トーストキュー', 'Tab state and toast queue') },
        ],
      },
      {
        title: l('レイアウト要素', 'Layout elements'),
        items: [
          { name: 'layout constants', sig: 'DIR_COL/ROW, ALIGN_*, JUSTIFY_*', d: l('Flexbox レイアウト定数', 'Flex layout enum constants') },
          { name: 'core elements', sig: 'div/Div, hstack/HStack, vstack/VStack, spacer/Spacer', d: l('基本レイアウト要素（JSX & チェーン両対応）', 'Core layout elements (JSX and chained)') },
          { name: 'Element fluent methods', sig: 'w/h/wFull/hFull/p/px/py/gap/bg/border/rounded/text/label/onClick/onHover/onCustomDraw/child/when', d: l('Tailwind 風チェーンメソッド（50+）', 'Tailwind-style chained API (50+)') },
          { name: 'Layout', sig: 'LayoutBox / computeLayout(root, availW, availH)', d: l('再帰 Flex レイアウト計算', 'Recursive flex layout computation') },
          { name: 'events', sig: 'hitTest / dispatchClick / dispatchHover', d: l('ヒットテスト・クリック／ホバー配送', 'Hit testing and event dispatch') },
        ],
      },
      {
        title: l('コンポーネント', 'Components'),
        items: [
          { name: 'typography', sig: 'Text / Heading / MutedText', d: l('タイポグラフィ要素', 'Typography elements') },
          { name: 'actions', sig: 'Button / IconButton / Badge / Tag', d: l('ボタン・バッジ・タグ', 'Buttons, badges, and tags') },
          { name: 'form controls', sig: 'Checkbox / Switch / Radio / Slider / Progress / TextInput', d: l('フォームコントロール一式', 'Form control components') },
          { name: 'card', sig: 'Card / CardHeader / CardTitle / CardDescription / CardContent / CardFooter', d: l('カード合成コンポーネント', 'Card surface and slots') },
          { name: 'structure', sig: 'Separator / Avatar / Skeleton / Alert / ToastBanner / EmptyState', d: l('区切り・アバター・警告・空状態', 'Structural and feedback components') },
          { name: 'navigation', sig: 'Tabs / Sidebar / SidebarItem / TitleBar / StatusBar / Breadcrumb / SplitPane', d: l('アプリシェル・ナビゲーション', 'Navigation and workspace shell') },
          { name: 'data display', sig: 'DataTable / UniformList / Modal', d: l('データテーブル・仮想リスト・モーダル', 'Data display and overlays') },
          { name: 'GPU', sig: 'WgpuSurface / CanvasElement / FpsOverlay', d: l('生 WebGPU 埋込・カスタム描画・FPS HUD', 'Embedded GPU, canvas, and FPS HUD') },
          { name: 'runtime', sig: 'renderLayout / WindowOptions / Window / App / wgpuiInit', d: l('レンダラ・ウィンドウ・イベントループ', 'Renderer, window, and event loop') },
          { name: 'PNG', sig: 'writePngRgba(path, w, h, rgba)', d: l('純 ErisScript PNG 保存', 'Pure ErisScript PNG encoder') },
        ],
      },
    ],
  },
  {
    id: 'eriten',
    title: 'eriten',
    version: '0.2.1',
    repo: 'https://github.com/ErisScript/eriten',
    summary: l(
      'eris-wgpu 上に構築された純 ErisScript（C コード・unsafe ゼロ）の Ebiten v2 互換 2D ゲームエンジン。',
      'Pure ErisScript (zero C, zero unsafe) Ebiten v2-compatible 2D game engine powered by eris-wgpu.',
    ),
    install: l(
      'eris install eriten\nWGPU_PKG_DIR="${ERIS_HOME:-$HOME/.eris}/store/registry/eris-wgpu-0.3.0"\nbash "$WGPU_PKG_DIR/scripts/fetch-prebuilt.sh"',
      'eris install eriten\nWGPU_PKG_DIR="${ERIS_HOME:-$HOME/.eris}/store/registry/eris-wgpu-0.3.0"\nbash "$WGPU_PKG_DIR/scripts/fetch-prebuilt.sh"',
    ),
    example: 'eriten.ers',
    exampleLabel: l('最小サンプル', 'Minimal example'),
    groups: [
      {
        title: l('ライフサイクル', 'Lifecycle'),
        items: [
          { name: 'initGraphics', sig: 'initGraphics / shutdownGraphics / printAdapter / adapterInfo / flush', d: l('描画バックエンド初期化・情報・解放', 'Graphics lifecycle and adapter info') },
          { name: 'drawCallCount', sig: 'drawCallCount / resetDrawCallCount', d: l('ドローコール計測', 'Draw-call profiling') },
        ],
      },
      {
        title: l('ウィンドウ', 'Window'),
        items: [
          { name: 'window config', sig: 'setWindowSize / windowSize / setWindowTitle / windowTitle', d: l('ウィンドウサイズ・タイトル操作', 'Window size and title') },
          { name: 'window flags', sig: 'setWindowResizable / setFullscreen / setVsyncEnabled', d: l('リサイズ・フルスクリーン・VSync 切替', 'Resizable, fullscreen, and VSync flags') },
          { name: 'cursor / DPI', sig: 'setCursorMode / setCursorShape / deviceScaleFactor', d: l('カーソル・HiDPI スケール', 'Cursor and DPI scale') },
        ],
      },
      {
        title: l('タイミング・型', 'Timing & types'),
        items: [
          { name: 'TPS / FPS', sig: 'setTPS / tps / actualTPS / actualFPS / tickCount', d: l('TPS／FPS 計測と制御', 'Tick rate and FPS counters') },
          { name: 'types', sig: 'Color / rgba / rgb / colorHex / Rect / rect', d: l('色・矩形ユーティリティ', 'Color and integer rectangle utilities') },
          { name: 'transforms', sig: 'GeoM / ColorScale / ColorM / Vertex', d: l('2D アフィン・5×4 カラー行列・頂点', 'Transforms, ColorM, and vertices') },
        ],
      },
      {
        title: l('画像・描画', 'Images & drawing'),
        items: [
          { name: 'Image', sig: 'Image / newImage / newImageFromRGBA', d: l('オフスクリーン GPU 画像', 'Offscreen GPU image') },
          { name: 'draw options', sig: 'DrawImageOptions / drawImageWithColorM / drawTrianglesWithColorM', d: l('画像・メッシュ描画オプション', 'Image and mesh draw helpers') },
          { name: 'Shader', sig: 'Shader / newShader / DrawRectShaderOptions / DrawTrianglesShaderOptions', d: l('カスタム WGSL シェーダ（4 テクスチャ対応）', 'Custom WGSL fragment shaders (up to 4 textures)') },
          { name: 'vector', sig: 'VectorPath / StrokeOptions / fillPath / strokePath', d: l('耳刈り塗りつぶし＆パス輪郭描画', 'Arbitrary vector path fill and stroke') },
          { name: 'shapes', sig: 'drawFilledRect / strokeRect / drawRoundedRect / drawFilledCircle / strokeCircle / drawLine', d: l('SDF 図形プリミティブ', 'SDF vector shapes') },
        ],
      },
      {
        title: l('テキスト', 'Text v2'),
        items: [
          { name: 'font source', sig: 'GoTextFaceSource / newGoTextFaceSource / loadFontFile', d: l('TrueType SFNT フォントソース読込', 'Pure ErisScript TTF loader') },
          { name: 'default fonts', sig: 'loadDefaultSansFont / Bold / Mono / JapaneseFont', d: l('OS 標準フォント自動読込', 'Default system font loaders') },
          { name: 'font face', sig: 'GoTextFace / newGoTextFace / TextDrawOptions / FontMetrics', d: l('フォントフェイス・アラインメント設定', 'Font face and layout options') },
          { name: 'text draw', sig: 'textAdvance / textMeasure / textDraw', d: l('計測・バッチ化 AA グリフアトラス描画', 'Measure and batched AA glyph atlas drawing') },
        ],
      },
      {
        title: l('入力', 'Input'),
        items: [
          { name: 'keyboard', sig: 'isKeyPressed / JustPressed / JustReleased / keyPressDuration / append*Keys / appendInputChars', d: l('キーボード入力・エッジ検出・文字入力', 'Keyboard polling and text input') },
          { name: 'mouse / touch / gamepad', sig: 'cursorPosition / wheel / isMouseButton* / touch* / gamepad*', d: l('マウス・タッチ・ゲームパッド一式', 'Mouse, wheel, touch, and gamepad') },
          { name: 'input constants', sig: 'KEY_* / MOUSE_BUTTON_* / GAMEPAD_BUTTON_* / advanceInputFrame', d: l('入力定数・フレーム更新', 'Input constants and frame step') },
        ],
      },
      {
        title: l('オーディオ・ユーティリティ', 'Audio & utilities'),
        items: [
          { name: 'audio', sig: 'AudioContext / newAudioContext / AudioPlayer', d: l('オーディオ再生・ミキシング', 'Audio context and player') },
          { name: 'WAV / SFX', sig: 'encodeWav / decodeWav / generateTone / generateLaserSfx / generateExplosionSfx', d: l('16-bit WAV 入出力・手続き型 SFX', '16-bit WAV codec and procedural SFX') },
          { name: 'debug print', sig: 'debugPrint / debugPrintAt / debugPrintAtColor', d: l('デバッグビットマップ文字描画', 'Debug text overlays') },
          { name: 'PNG', sig: 'saveImageAsPNG / newImageFromPNG / newImageFromFile', d: l('純 ErisScript PNG 保存・読込', 'PNG encode and decode helpers') },
          { name: 'game loop', sig: 'Game / GameWithLayoutF / RunGameOptions / stepGame / runGameHeadless / runGameWithOptions / runGame', d: l('ゲームループ実行（ヘッドレス／ウィンドウ）', 'Game interface and runners (headless / windowed)') },
        ],
      },
    ],
  },
]

export function findEcosystemApi(id: string): EcosystemApi | undefined {
  return ECOSYSTEM_APIS.find((a) => a.id === id)
}
