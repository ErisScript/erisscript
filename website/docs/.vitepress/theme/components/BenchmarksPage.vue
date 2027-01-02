<script setup lang="ts">
import { computed } from 'vue'
import { useUiLang } from '../composables/useSite'
import { BENCH_MEASURED_TAG, BENCH_ENVIRONMENT } from '../data/benchmarks'
import BenchChart from './BenchChart.vue'

const props = defineProps<{ version: string }>()
const { isJa } = useUiLang()

const benchFile = computed(() =>
  isJa.value
    ? 'https://github.com/ErisScript/erisscript/blob/main/BENCH_ja.md'
    : 'https://github.com/ErisScript/erisscript/blob/main/BENCH.md',
)
</script>

<template>
  <div class="bench-page">
    <p class="bench-lead">
      {{ isJa
        ? 'ErisScript は「あらゆる処理で Rust / C を上回る」ことを主張していません。小さなマイクロベンチマークにおける現時点のコード生成品質とランタイム特性を正直に公開します（Linux x64 / GitHub Actions Ubuntu 24.04 VM、structs 7 回・その他 5 回、中央値 ± 標準偏差）。'
        : 'ErisScript does not claim to beat Rust or C on every workload. We honestly publish current code generation quality and runtime characteristics on small microbenchmarks (Linux x64 / GitHub Actions Ubuntu 24.04 VM; 7 runs for structs, 5 for others; median ± sd).' }}
    </p>
    <div class="bench-callout">
      <strong>{{ isJa ? '計測バージョン:' : 'Measured version:' }}</strong>
      {{ BENCH_MEASURED_TAG }}（{{ BENCH_ENVIRONMENT }}）。
      {{ isJa
        ? 'bench-dev.yml run 53270581784 の実測値（PR #195 時点、クラシック 6 項目すべて Rust 比 1.04×〜36.93×）を掲載しています。PR #197 の早期 DCE は後続でマージ済みです。'
        : 'Measurements from bench-dev.yml run 53270581784 (at PR #195; all 6 classic workloads run 1.04×–36.93× faster than Rust). Early DCE from PR #197 landed right after.' }}
    </div>

    <BenchChart full />

    <p class="bench-note">
      {{ isJa ? '詳細な計測条件・過去バージョンの変遷・ローカル再現手順は ' : 'For detailed conditions, version history, and local reproduction steps, see ' }}
      <a :href="benchFile" target="_blank" rel="noreferrer">{{ isJa ? 'BENCH_ja.md' : 'BENCH.md' }}</a>
      {{ isJa ? ' を参照してください。' : '.' }}
    </p>
  </div>
</template>

<style scoped>
.bench-lead {
  font-size: 14.5px;
  line-height: 1.8;
  color: var(--vp-c-text-2);
}

.bench-callout {
  margin: 16px 0 22px;
  padding: 11px 14px;
  border: 1px solid var(--vp-c-divider);
  border-left: 3px solid var(--vp-c-brand-1);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  font-size: 13px;
  line-height: 1.6;
  color: var(--vp-c-text-2);
}

.bench-note {
  margin-top: 24px;
  font-size: 12.5px;
  color: var(--vp-c-text-2);
}

.bench-note a {
  color: var(--vp-c-brand-1);
  font-weight: 600;
  text-decoration: none;
}
</style>
