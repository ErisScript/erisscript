<script setup lang="ts">
import { computed } from 'vue'
import { useUiLang } from '../composables/useSite'
import { snippetHtml, snippetText } from '../data/snippets'
import { versionFromPath } from '../data/versions'
import CodeTabs from './CodeTabs.vue'
import CodeBlock from './CodeBlock.vue'
import ScreenshotFrame from './ScreenshotFrame.vue'

const props = defineProps<{ version: string }>()
const { isJa } = useUiLang()
const tag = computed(() => versionFromPath(`/${props.version}/`).tag)
const isLatest = computed(() => props.version !== 'v1.3.x')

const wgpuTabs = computed(() => [
  { label: 'JSX', code: snippetText('jsx-dashboard', tag.value), html: snippetHtml('jsx-dashboard', tag.value) },
  {
    label: isJa.value ? 'チェーンメソッド' : 'Chained methods',
    code: snippetText('chain-dashboard', tag.value),
    html: snippetHtml('chain-dashboard', tag.value),
  },
  {
    label: isJa.value ? 'ビルド手順' : 'Build & run',
    code: snippetText(isLatest.value ? 'wgpu-build-v14' : 'wgpu-build-v13', tag.value),
    html: snippetHtml(isLatest.value ? 'wgpu-build-v14' : 'wgpu-build-v13', tag.value),
  },
])
</script>

<template>
  <div class="examples">
    <article class="example-card">
      <h2>1. <code>std:ui</code> + <code>eris-wgpu</code> {{ isJa ? 'ダッシュボード' : 'dashboard' }}（<code>examples/wgpu_ui_app.ers</code>）</h2>
      <p>
        {{ isJa
          ? 'JSX 構文とチェーンメソッド構文の両方で完全に同一の UiNode ツリーを生成し、renderToString(jsx) === renderToString(chained) を実行時検証。Vulkan（llvmpipe / 実 GPU）+ WGSL SDF シェーダでオフスクリーン描画し、純 ErisScript PNG エンコーダで保存した実画像です。'
          : 'Builds the exact same UiNode tree with both JSX and chained methods, asserts renderToString(jsx) === renderToString(chained) at runtime, renders offscreen with Vulkan (llvmpipe / real GPU) and a WGSL SDF shader, and writes the PNG with a pure ErisScript encoder.' }}
      </p>
      <ScreenshotFrame
        src="/wgpu_ui_demo.png"
        alt="Real eris-wgpu + std:ui dashboard capture"
        caption-title="wgpu_adapter: llvmpipe (Vulkan 1.3) · WGSL SDF Rounded Rect + 5×7 Bitmap Text"
        caption-meta="960×600 PNG · trees_match: true"
      />
      <CodeTabs :tabs="wgpuTabs" />
    </article>

    <article class="example-card">
      <h2>2. <code>wgpui-kit</code> + <code>eris-wgpu</code> {{ isJa ? 'デスクトップ UI ショーケース' : 'desktop UI showcase' }}</h2>
      <p>
        {{ isJa
          ? 'Neutral Zinc shadcn テーマ・TitleBar・Sidebar・Tabs・Form Controls・DataTable・埋め込み WgpuSurface・CanvasElement を 1080×700 PNG として実機 Vulkan 描画したキャプチャです。'
          : 'A real Vulkan 1080×700 capture showcasing the Neutral Zinc shadcn theme, TitleBar, Sidebar, Tabs, Form Controls, DataTable, embedded WgpuSurface, and CanvasElement.' }}
      </p>
      <ScreenshotFrame
        src="/wgpui_kit_showcase.png"
        alt="wgpui-kit desktop UI showcase captured on Vulkan"
        caption-title="ErisScript/wgpui-kit · examples/showcase_app.ers"
        caption-meta="1080×700 PNG · 36 draw calls · Zero VDOM"
        :zoomable="false"
      />
      <CodeBlock :code="snippetText('wgpui')" :html="snippetHtml('wgpui')" filename="showcase.ers" />
    </article>

    <article class="example-card">
      <h2>3. <code>std:http</code> {{ isJa ? '軽量ルーター & サーバー' : 'lightweight router & server' }}</h2>
      <p>
        {{ isJa
          ? 'HttpRouter のチェーンメソッド API で GET/POST ルートを簡潔に定義できます。'
          : 'Define GET/POST routes concisely with the fluent HttpRouter API.' }}
      </p>
      <CodeBlock :code="snippetText('http', tag)" :html="snippetHtml('http', tag)" filename="server.ers" />
    </article>

    <article class="example-card">
      <h2>4. <code>async</code> / <code>await</code> &amp; <code>std:sync</code>（<code>Mutex</code> / <code>atomic</code>）</h2>
      <p>
        {{ isJa
          ? '独自構文なしで安全な共有状態とマルチコア並列処理を書けます。'
          : 'Write safe shared state and multicore concurrency with zero custom syntax.' }}
      </p>
      <CodeBlock :code="snippetText('sync')" :html="snippetHtml('sync')" filename="workers.ers" />
    </article>

    <article class="example-card">
      <h2>5. <code>std:wasm</code> — <code>.wasm</code> {{ isJa ? 'モジュール読み込み & 出力' : 'module loading & output' }}</h2>
      <p>
        {{ isJa
          ? 'ネイティブ実行ファイルから外部 .wasm を直接呼び出し、燃料（fuel）制限やメモリ上限も制御可能です。'
          : 'Invoke external .wasm modules from native binaries with fuel metering and memory limits.' }}
      </p>
      <CodeBlock :code="snippetText('wasm-instance')" :html="snippetHtml('wasm-instance')" filename="wasm_host.ers" />
    </article>

    <template v-if="isLatest">
      <article class="example-card">
        <h2>6. {{ isJa ? 'タプル型 & 分割代入' : 'Tuple types & destructuring' }}</h2>
        <p>
          {{ isJa
            ? '多値返却、ネスト分割、残余要素、デフォルト値、分割代入、for-of での分割を含むタプル・分割代入のサンプルです。'
            : 'Multi-value returns, nested patterns, rest elements, defaults, destructuring assignment, and for-of destructuring.' }}
        </p>
        <CodeBlock :code="snippetText('tuple')" :html="snippetHtml('tuple')" filename="tuple.ers" />
      </article>

      <article class="example-card">
        <h2>7. <code>std:datetime</code> — {{ isJa ? 'タイムゾーン・ISO 8601・期間' : 'time zones, ISO 8601, durations' }}</h2>
        <p>
          {{ isJa
            ? '同梱の DST ルール付きタイムゾーンで UTC タイムスタンプをローカル日時へ変換し、ISO 8601 / 期間を相互変換します。'
            : 'Convert UTC timestamps to local time using bundled DST-aware zones, and parse/format ISO 8601 dates and durations.' }}
        </p>
        <CodeBlock :code="snippetText('datetime')" :html="snippetHtml('datetime')" filename="datetime.ers" />
      </article>

      <article class="example-card">
        <h2>8. <code>std:cli</code> — {{ isJa ? '型安全な CLI ビルダー' : 'type-safe CLI builder' }}</h2>
        <p>
          {{ isJa
            ? 'オプション・サブコマンド宣言から、パース、--help / --version、ハンドラ配送、シェル補完を自動生成します。'
            : 'Declare options and subcommands once to get parsing, --help / --version, handler dispatch, and shell completions.' }}
        </p>
        <CodeBlock :code="snippetText('cli-lib')" :html="snippetHtml('cli-lib')" filename="cli.ers" />
      </article>

      <article class="example-card">
        <h2>9. <code>std:log</code> &amp; <code>std:trace</code> — {{ isJa ? '構造化ログ＆スパン計測' : 'structured logging & span timing' }}</h2>
        <p>
          {{ isJa
            ? 'stderr へのテキスト／JSON ログと、W3C Trace Context / OpenTelemetry 互換のトレース ID を提供します。'
            : 'Text/JSON logging to stderr plus W3C Trace Context / OpenTelemetry-shaped trace ids and spans.' }}
        </p>
        <CodeBlock :code="snippetText('log-trace')" :html="snippetHtml('log-trace')" filename="observability.ers" />
      </article>
    </template>
  </div>
</template>

<style scoped>
.examples {
  display: flex;
  flex-direction: column;
  gap: 24px;
}

.example-card {
  padding: 22px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 14px;
  background: var(--vp-c-bg-soft);
}

.example-card h2 {
  margin: 0 0 10px;
  border-top: 0;
  font-size: 1.1rem;
  font-weight: 700;
}

.example-card p {
  font-size: 13.5px;
  line-height: 1.75;
  color: var(--vp-c-text-2);
}

.example-card :deep(.screenshot-frame) {
  margin: 14px 0;
}
</style>
