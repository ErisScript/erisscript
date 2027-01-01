<script setup lang="ts">
import { computed, ref } from 'vue'
import { useUiLang, pageHref, langFromPath } from '../composables/useSite'
import { LATEST_VERSION } from '../data/versions'
import { pick } from '../data/api-types'
import { HERO, ECOSYSTEM_REPOS, FEATURES, RELEASES_URL } from '../data/ecosystem'
import { snippetHtml, snippetText } from '../data/snippets'
import { BENCH_MEASURED_TAG } from '../data/benchmarks'
import { useRoute } from 'vitepress'
import CodeTabs from './CodeTabs.vue'
import ScreenshotFrame from './ScreenshotFrame.vue'
import BenchChart from './BenchChart.vue'

const { lang, isJa } = useUiLang()
const route = useRoute()

const tag = computed(() => LATEST_VERSION.tag)
const isEn = computed(() => langFromPath(route.path) === 'en')
const base = computed(() => `${isEn.value ? '/en' : '/ja'}/docs`)

const copied = ref(false)
const installCmd = 'eris update @latest'
async function copyInstall() {
  try {
    await navigator.clipboard.writeText(installCmd)
    copied.value = true
    setTimeout(() => {
      copied.value = false
    }, 1400)
  } catch {
    // clipboard unavailable
  }
}

const heroTabs = computed(() => [
  { label: 'hello.ers', code: snippetText('hello', tag.value), html: snippetHtml('hello', tag.value) },
  { label: 'CLI', code: snippetText('cli', tag.value), html: snippetHtml('cli', tag.value) },
  { label: 'Wasm32', code: snippetText('wasm-build', tag.value), html: snippetHtml('wasm-build', tag.value) },
])

const showcaseTabs = computed(() => [
  { label: 'JSX', code: snippetText('jsx-dashboard', tag.value), html: snippetHtml('jsx-dashboard', tag.value) },
  {
    label: isJa.value ? 'チェーンメソッド' : 'Chained methods',
    code: snippetText('chain-dashboard', tag.value),
    html: snippetHtml('chain-dashboard', tag.value),
  },
])

const specs = computed(() => {
  const tests = '109'
  return [
    {
      value: 'LLVM 18',
      label: isJa.value ? 'ネイティブ AOT & Wasm32' : 'Native AOT & Wasm32',
    },
    {
      value: '98.1 KB',
      label: isJa.value ? 'hello stripped（非 strip 111.2 KB）' : 'hello stripped (111.2 KB unstripped)',
    },
    {
      value: tests,
      label: isJa.value ? '言語テストケース & 固定点 stage2=stage3' : 'Language test cases & fixed point stage2=stage3',
    },
    {
      value: '1.73×',
      label: isJa.value ? 'structs vs Rust（v1.3.3 TBAA 最適化）' : 'structs vs Rust (v1.3.3 TBAA)',
    },
  ]
})

const ecosystem = computed(() =>
  ECOSYSTEM_REPOS.map((repo) => ({
    ...repo,
    versionText: repo.name === 'erisscript' ? `v${tag.value.replace(/^v/, '')}` : repo.version,
    descText: pick(repo.desc, lang.value),
    link: repo.internal ? pageHref(`${base.value}${repo.internal}`) : repo.href,
    external: !repo.internal,
  })),
)

const features = computed(() =>
  FEATURES.map((f) => ({
    idx: f.idx,
    title: pick(f.title, lang.value),
    body: pick(f.body, lang.value),
  })),
)
</script>

<template>
  <div class="hp">
    <div class="hp-container">
      <section class="hp-hero">
        <div class="hp-hero-grid">
          <div class="hp-hero-copy">
            <div class="hp-meta">
              <span class="hp-dot" aria-hidden="true" />
              {{ tag }} · {{ pick(HERO.meta, lang) }}
            </div>
            <h1 class="hp-title">{{ pick(HERO.title, lang) }}</h1>
            <p class="hp-lead">{{ pick(HERO.lead, lang) }}</p>
            <div class="hp-cta">
              <a class="hp-btn hp-btn-primary" :href="pageHref(`${base}/guide/getting-started`)">
                {{ isJa ? 'ドキュメントを読む' : 'Read the docs' }}
              </a>
              <a class="hp-btn" :href="pageHref(`${base}/registry`)">
                {{ isJa ? 'パッケージを探す' : 'Browse packages' }}
              </a>
              <a class="hp-btn" :href="pageHref(`${isEn ? '/en' : '/ja'}/releases`)">
                {{ isJa ? 'リリースノート' : 'Release notes' }}
              </a>
              <a class="hp-btn" :href="`${RELEASES_URL}/tag/${tag}`" target="_blank" rel="noreferrer">
                {{ isJa ? `${tag} ダウンロード` : `Download ${tag}` }}
              </a>
            </div>
            <div class="hp-cmd">
              <code><span class="hp-prompt">$</span> {{ installCmd }}</code>
              <button class="hp-cmd-copy" type="button" @click="copyInstall">
                {{ copied ? (isJa ? 'コピー済み' : 'Copied') : isJa ? 'コピー' : 'Copy' }}
              </button>
            </div>
          </div>
          <CodeTabs :tabs="heroTabs" />
        </div>

        <div class="hp-specs">
          <div v-for="spec in specs" :key="spec.label" class="hp-spec">
            <div class="hp-spec-value">{{ spec.value }}</div>
            <div class="hp-spec-label">{{ spec.label }}</div>
          </div>
        </div>
      </section>

      <section class="hp-section">
        <div class="hp-section-head">
          <h2>{{ isJa ? 'エコシステム' : 'Ecosystem' }}</h2>
          <p>{{ isJa ? 'ErisScript Organization で管理する公式リポジトリ群。' : 'Official repositories maintained under the ErisScript Organization.' }}</p>
        </div>
        <div class="hp-eco-grid">
          <a
            v-for="repo in ecosystem"
            :key="repo.name"
            class="hp-eco-card"
            :href="repo.link"
            :target="repo.external ? '_blank' : undefined"
            :rel="repo.external ? 'noreferrer' : undefined"
          >
            <div class="hp-eco-head">
              <span class="hp-eco-name">{{ repo.name }}</span>
              <span class="hp-eco-ver">{{ repo.versionText }}</span>
            </div>
            <p>{{ repo.descText }}</p>
          </a>
        </div>
      </section>

      <section class="hp-section">
        <div class="hp-section-head">
          <h2>{{ isJa ? 'std:ui + eris-wgpu GUI デモ' : 'std:ui + eris-wgpu GUI demo' }}</h2>
          <p>
            {{ isJa
              ? 'JSX 構文とチェーンメソッド構文の両方で同一のダッシュボードツリーを構築し、実機 eris-wgpu（Vulkan / WGSL SDF シェーダ）で描画した実際のキャプチャです。クリックで拡大表示できます。'
              : 'Both JSX and fluent chained methods construct the exact same dashboard tree, rendered on a real eris-wgpu (Vulkan / WGSL SDF shader) device. Click the image to enlarge.' }}
          </p>
        </div>
        <div class="hp-showcase">
          <ScreenshotFrame
            src="/wgpu_ui_demo.png"
            alt="ErisScript std:ui + eris-wgpu rendered dashboard"
            caption-title="examples/wgpu_ui_app.ers → eris-wgpu (Vulkan / WGSL)"
            :caption-meta="'960×600 PNG · trees_match: true'"
          />
          <CodeTabs :tabs="showcaseTabs" />
        </div>
        <div class="hp-more">
          <a class="hp-btn" :href="pageHref(`${base}/examples`)">
            {{ isJa ? '作例を見る →' : 'View examples →' }}
          </a>
        </div>
      </section>

      <section class="hp-section">
        <div class="hp-section-head">
          <h2>{{ isJa ? '設計と特長' : 'Architecture & features' }}</h2>
          <p>{{ isJa ? '書きやすさと低レイヤ性能を両立するためのアーキテクチャ。' : 'Designed for JavaScript familiarity with systems-level performance.' }}</p>
        </div>
        <div class="hp-features">
          <article v-for="f in features" :key="f.idx" class="hp-feature">
            <div class="hp-feature-idx">{{ f.idx }}</div>
            <h3>{{ f.title }}</h3>
            <p>{{ f.body }}</p>
          </article>
        </div>
      </section>

      <section class="hp-section">
        <div class="hp-section-head">
          <h2>{{ isJa ? `Linux x64 マイクロベンチマーク（${BENCH_MEASURED_TAG} 計測）` : `Linux x64 microbenchmarks (measured on ${BENCH_MEASURED_TAG})` }}</h2>
          <p>
            {{ isJa
              ? 'ErisScript は「あらゆる処理で Rust / C を上回る」ことを主張していません。小さなマイクロベンチマークにおける現時点のコード生成品質とランタイム特性を正直に公開します（rustc -O / gcc -O3 比較、中央値 ± 標準偏差）。'
              : 'ErisScript does not claim to beat Rust / C on every workload. These are honest results of current code generation quality on small microbenchmarks (vs rustc -O / gcc -O3, median ± sd).' }}
          </p>
        </div>
        <BenchChart />
        <div class="hp-more">
          <a class="hp-btn" :href="pageHref(`${base}/benchmarks`)">
            {{ isJa ? '詳細データ・技術検証メモ →' : 'Full results & technical notes →' }}
          </a>
        </div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.hp {
  padding-bottom: 48px;
}

.hp-container {
  max-width: 1152px;
  margin: 0 auto;
  padding: 32px 24px 0;
}

.hp-hero-grid {
  display: grid;
  grid-template-columns: 1fr;
  gap: 28px;
  align-items: start;
}

@media (min-width: 960px) {
  .hp-hero-grid {
    grid-template-columns: 1.02fr 1fr;
  }
}

.hp-meta {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 4px 10px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 999px;
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 500;
}

.hp-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--vp-c-brand-1);
}

.hp-title {
  margin: 16px 0 12px;
  border: 0;
  font-size: clamp(1.9rem, 3.6vw, 2.75rem);
  font-weight: 700;
  line-height: 1.22;
  letter-spacing: -0.03em;
  color: var(--vp-c-text-1);
}

.hp-lead {
  margin: 0 0 20px;
  font-size: 15px;
  line-height: 1.75;
  color: var(--vp-c-text-2);
}

.hp-cta {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  margin-bottom: 16px;
}

.hp-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 8px 16px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 13px;
  font-weight: 600;
  text-decoration: none;
  transition: border-color 0.2s, color 0.2s, background-color 0.2s;
}

.hp-btn:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
}

.hp-btn-primary {
  border-color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-1);
  color: #fff;
}

.hp-btn-primary:hover {
  background: var(--vp-c-brand-2);
  color: #fff;
}

.hp-cmd {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  font-family: var(--vp-font-family-mono);
  font-size: 13px;
}

.hp-cmd code {
  background: transparent;
  color: var(--vp-c-text-1);
}

.hp-prompt {
  color: var(--vp-c-brand-1);
  font-weight: 700;
}

.hp-cmd-copy {
  padding: 3px 10px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 7px;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12px;
  cursor: pointer;
}

.hp-cmd-copy:hover {
  color: var(--vp-c-brand-1);
  border-color: var(--vp-c-brand-1);
}

.hp-specs {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
  margin: 36px 0 0;
}

@media (min-width: 768px) {
  .hp-specs {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }
}

.hp-spec {
  padding: 14px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
}

.hp-spec-value {
  font-family: var(--vp-font-family-mono);
  font-size: 20px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.hp-spec-label {
  margin-top: 4px;
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--vp-c-text-2);
}

.hp-section {
  margin-top: 56px;
}

.hp-section-head {
  margin-bottom: 20px;
}

.hp-section-head h2 {
  margin: 0 0 8px;
  border-top: 0;
  font-size: 1.45rem;
  font-weight: 700;
  letter-spacing: -0.02em;
}

.hp-section-head p {
  margin: 0;
  font-size: 13.5px;
  line-height: 1.7;
  color: var(--vp-c-text-2);
}

.hp-eco-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
  gap: 12px;
}

.hp-eco-card {
  display: block;
  padding: 16px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
  text-decoration: none;
  transition: border-color 0.2s, transform 0.2s;
}

.hp-eco-card:hover {
  border-color: var(--vp-c-brand-1);
  transform: translateY(-1px);
}

.hp-eco-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
}

.hp-eco-name {
  font-family: var(--vp-font-family-mono);
  font-size: 14px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.hp-eco-ver {
  padding: 2px 8px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 999px;
  font-size: 11px;
  color: var(--vp-c-text-2);
}

.hp-eco-card p {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.6;
  color: var(--vp-c-text-2);
}

.hp-showcase {
  display: grid;
  grid-template-columns: 1fr;
  gap: 20px;
}

@media (min-width: 960px) {
  .hp-showcase {
    grid-template-columns: 1fr 1fr;
    align-items: start;
  }
}

.hp-more {
  margin-top: 20px;
}

.hp-features {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
  gap: 12px;
}

.hp-feature {
  padding: 18px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
}

.hp-feature-idx {
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  font-weight: 700;
  color: var(--vp-c-brand-1);
}

.hp-feature h3 {
  margin: 8px 0 6px;
  font-size: 14px;
  font-weight: 600;
}

.hp-feature p {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.65;
  color: var(--vp-c-text-2);
}
</style>
