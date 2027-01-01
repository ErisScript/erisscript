<script setup lang="ts">
import { computed } from 'vue'
import { useUiLang } from '../composables/useSite'
import { pick } from '../data/api-types'
import {
  BENCH_ROWS,
  BENCH_AUDIT_NOTES,
  BENCH_MEASURED_TAG,
  BENCH_ENVIRONMENT,
} from '../data/benchmarks'

const props = defineProps<{
  full?: boolean
}>()

const { lang, isJa } = useUiLang()

const rows = computed(() =>
  BENCH_ROWS.map((row) => {
    const max = Math.max(row.eris, row.rust, row.c)
    return {
      ...row,
      pctEris: Math.max(2, (row.eris / max) * 100).toFixed(1),
      pctRust: Math.max(2, (row.rust / max) * 100).toFixed(1),
      pctC: Math.max(2, (row.c / max) * 100).toFixed(1),
      noteText: pick(row.note, lang.value),
    }
  }),
)

const auditNotes = computed(() =>
  BENCH_AUDIT_NOTES.map((n) => ({
    title: pick(n.title, lang.value),
    body: pick(n.body, lang.value),
  })),
)

const legend = computed(() => [
  { cls: 'eris', label: `ErisScript ${BENCH_MEASURED_TAG} (--release)` },
  { cls: 'rust', label: 'Rust (rustc -O)' },
  { cls: 'c', label: 'C (gcc -O3)' },
])
</script>

<template>
  <div class="bench">
    <div class="bench-legend">
      <span v-for="item in legend" :key="item.cls" class="legend-item">
        <span class="legend-swatch" :class="item.cls" />
        {{ item.label }}
      </span>
    </div>

    <div class="bench-list">
      <div v-for="row in rows" :key="row.name" class="bench-row">
        <div class="bench-row-head">
          <span class="bench-name">{{ row.name }}</span>
          <span class="bench-badge" :class="`tone-${row.tone}`">{{ row.noteText }}</span>
        </div>
        <div class="bar-group">
          <div class="bar-line">
            <span class="bar-lang">ErisScript</span>
            <div class="bar-track"><div class="bar-fill eris" :style="{ width: row.pctEris + '%' }" /></div>
            <span class="bar-time"><strong>{{ row.eris.toFixed(4) }}s</strong></span>
          </div>
          <div class="bar-line">
            <span class="bar-lang">Rust -O</span>
            <div class="bar-track"><div class="bar-fill rust" :style="{ width: row.pctRust + '%' }" /></div>
            <span class="bar-time">{{ row.rust.toFixed(4) }}s</span>
          </div>
          <div class="bar-line">
            <span class="bar-lang">C gcc -O3</span>
            <div class="bar-track"><div class="bar-fill c" :style="{ width: row.pctC + '%' }" /></div>
            <span class="bar-time">{{ row.c.toFixed(4) }}s</span>
          </div>
        </div>
      </div>
    </div>

    <template v-if="full">
      <h2 class="bench-subtitle">
        {{ isJa ? `詳細データ（${BENCH_ENVIRONMENT} · ${BENCH_MEASURED_TAG}）` : `Detailed results (${BENCH_ENVIRONMENT} · ${BENCH_MEASURED_TAG})` }}
      </h2>
      <div class="bench-table-wrap">
        <table class="bench-table">
          <thead>
            <tr>
              <th>{{ isJa ? 'ベンチマーク' : 'Benchmark' }}</th>
              <th class="num">ErisScript med ± sd (min–max)</th>
              <th class="num">Rust (-O)</th>
              <th class="num">C (gcc -O3)</th>
              <th class="num">{{ isJa ? 'Rust 比' : 'vs Rust' }}</th>
              <th class="num">{{ isJa ? 'C 比' : 'vs C' }}</th>
              <th class="num">{{ isJa ? 'コンパイル' : 'Compile' }}</th>
              <th class="num">{{ isJa ? '非 strip / strip' : 'Unstripped / stripped' }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="row in rows" :key="row.name">
              <td><code>{{ row.name }}</code></td>
              <td class="num">
                <strong>{{ row.eris.toFixed(4) }}s</strong> ± {{ row.sd.toFixed(4) }}
                ({{ row.min.toFixed(4) }}–{{ row.max.toFixed(4) }})
              </td>
              <td class="num">{{ row.rust.toFixed(4) }}s</td>
              <td class="num">{{ row.c.toFixed(4) }}s</td>
              <td class="num" :class="`ratio-${row.tone}`">{{ row.vsRust }}</td>
              <td class="num">{{ row.vsC }}</td>
              <td class="num">{{ row.compile }}</td>
              <td class="num">{{ row.size }}</td>
            </tr>
          </tbody>
        </table>
      </div>

      <div class="audit-grid">
        <article v-for="note in auditNotes" :key="note.title" class="audit-card">
          <h3>{{ note.title }}</h3>
          <p v-html="note.body" />
        </article>
      </div>
    </template>
  </div>
</template>

<style scoped>
.bench-legend {
  display: flex;
  flex-wrap: wrap;
  gap: 16px;
  margin-bottom: 20px;
  font-size: 13px;
  color: var(--vp-c-text-2);
}

.legend-item {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.legend-swatch {
  width: 10px;
  height: 10px;
  border-radius: 3px;
}

.legend-swatch.eris { background: var(--vp-c-brand-1); }
.legend-swatch.rust { background: #71717a; }
.legend-swatch.c { background: #3b82f6; }

.bench-list {
  display: flex;
  flex-direction: column;
  gap: 18px;
}

.bench-row {
  padding: 14px 16px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
}

.bench-row-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 10px;
}

.bench-name {
  font-family: var(--vp-font-family-mono);
  font-size: 13px;
  font-weight: 600;
}

.bench-badge {
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 600;
  border: 1px solid transparent;
}

.tone-success { color: #15803d; background: rgba(21, 128, 61, 0.1); border-color: rgba(21, 128, 61, 0.25); }
.tone-info { color: #1d4ed8; background: rgba(29, 78, 216, 0.1); border-color: rgba(29, 78, 216, 0.25); }
.tone-muted { color: var(--vp-c-text-2); background: var(--vp-c-bg-alt); border-color: var(--vp-c-divider); }
.tone-warning { color: #b45309; background: rgba(180, 83, 9, 0.1); border-color: rgba(180, 83, 9, 0.25); }

.dark .tone-success { color: #4ade80; }
.dark .tone-info { color: #93c5fd; }
.dark .tone-warning { color: #fbbf24; }

.bar-group {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.bar-line {
  display: grid;
  grid-template-columns: 88px 1fr 78px;
  align-items: center;
  gap: 10px;
  font-size: 12px;
}

.bar-lang {
  color: var(--vp-c-text-2);
}

.bar-track {
  height: 10px;
  border-radius: 999px;
  background: var(--vp-c-bg-alt);
  overflow: hidden;
}

.bar-fill {
  height: 100%;
  border-radius: 999px;
}

.bar-fill.eris { background: var(--vp-c-brand-1); }
.bar-fill.rust { background: #71717a; }
.bar-fill.c { background: #3b82f6; }

.bar-time {
  text-align: right;
  font-family: var(--vp-font-family-mono);
  color: var(--vp-c-text-1);
}

.bench-subtitle {
  margin: 40px 0 14px;
  border-top: 0;
  font-size: 1.2rem;
}

.bench-table-wrap {
  overflow-x: auto;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
}

.bench-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
}

.bench-table th,
.bench-table td {
  padding: 10px 12px;
  border-bottom: 1px solid var(--vp-c-divider);
  text-align: left;
  white-space: nowrap;
}

.bench-table thead th {
  background: var(--vp-c-bg-alt);
  font-weight: 600;
  color: var(--vp-c-text-2);
}

.bench-table tbody tr:last-child td {
  border-bottom: 0;
}

.bench-table .num {
  text-align: right;
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
}

.ratio-success { color: #15803d; font-weight: 600; }
.ratio-info { color: #1d4ed8; font-weight: 600; }
.ratio-warning { color: #b45309; font-weight: 600; }
.ratio-muted { color: var(--vp-c-text-2); }

.dark .ratio-success { color: #4ade80; }
.dark .ratio-info { color: #93c5fd; }
.dark .ratio-warning { color: #fbbf24; }

.audit-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
  gap: 14px;
  margin-top: 28px;
}

.audit-card {
  padding: 16px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
}

.audit-card h3 {
  margin: 0 0 8px;
  border: 0;
  font-size: 13px;
  font-weight: 600;
}

.audit-card p {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.65;
  color: var(--vp-c-text-2);
}
</style>
