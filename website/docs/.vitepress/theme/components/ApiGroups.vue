<script setup lang="ts">
import { computed, ref } from 'vue'
import { useUiLang } from '../composables/useSite'
import { pick, sinceAllows, itemAnchor, type ApiGroup } from '../data/api-types'

const props = defineProps<{
  groups: ApiGroup[]
  version?: string
  scope: string
}>()

const { lang, isJa } = useUiLang()
const query = ref('')

const normalizedGroups = computed(() =>
  props.groups
    .map((group) => {
      const items = group.items
        .filter((item) => (props.version ? sinceAllows(item.since, props.version) : true))
        .map((item) => ({
          name: item.name,
          sig: item.sig,
          desc: pick(item.d, lang.value),
          anchor: itemAnchor(props.scope, item.name),
          search: `${item.name} ${item.sig} ${pick(item.d, lang.value)}`.toLowerCase(),
        }))
      return {
        title: pick(group.title, lang.value),
        items,
      }
    })
    .filter((g) => g.items.length > 0),
)

const terms = computed(() =>
  query.value
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean),
)

const visibleGroups = computed(() =>
  normalizedGroups.value
    .map((group) => ({
      title: group.title,
      items: group.items.filter((item) => terms.value.every((term) => item.search.includes(term))),
    }))
    .filter((g) => g.items.length > 0),
)

const total = computed(() => normalizedGroups.value.reduce((sum, g) => sum + g.items.length, 0))
const shown = computed(() => visibleGroups.value.reduce((sum, g) => sum + g.items.length, 0))
</script>

<template>
  <div class="api-groups">
    <div class="api-filter-bar">
      <input
        v-model="query"
        class="api-filter-input"
        type="search"
        :placeholder="isJa ? 'シンボル・シグネチャ・説明で絞り込み…' : 'Filter by symbol, signature, or description…'"
        autocomplete="off"
      />
      <span class="api-filter-count">{{ shown }} / {{ total }}</span>
    </div>

    <div v-for="group in visibleGroups" :key="group.title" class="api-group">
      <h3 class="api-group-title">{{ group.title }}</h3>
      <div class="api-table-wrap">
        <table class="api-table">
          <thead>
            <tr>
              <th>{{ isJa ? 'シグネチャ' : 'Signature' }}</th>
              <th>{{ isJa ? '説明' : 'Description' }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="item in group.items" :id="item.anchor" :key="item.name">
              <td class="api-sig"><code>{{ item.sig }}</code></td>
              <td class="api-desc">{{ item.desc }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <p v-if="visibleGroups.length === 0" class="api-empty">
      {{ isJa ? '一致する項目がありません。' : 'No matching entries.' }}
    </p>
  </div>
</template>

<style scoped>
.api-filter-bar {
  display: flex;
  align-items: center;
  gap: 12px;
  margin: 16px 0 20px;
}

.api-filter-input {
  flex: 1;
  height: 38px;
  padding: 0 12px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-1);
  font-size: 13px;
  outline: none;
}

.api-filter-input:focus {
  border-color: var(--vp-c-brand-1);
}

.api-filter-count {
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  color: var(--vp-c-text-2);
  white-space: nowrap;
}

.api-group {
  margin-bottom: 24px;
}

.api-group-title {
  margin: 0 0 10px;
  border-top: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--vp-c-text-2);
  text-transform: uppercase;
  letter-spacing: 0.04em;
}

.api-table-wrap {
  overflow-x: auto;
  border: 1px solid var(--vp-c-divider);
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
}

.api-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 13px;
}

.api-table th,
.api-table td {
  padding: 10px 14px;
  border-bottom: 1px solid var(--vp-c-divider);
  text-align: left;
  vertical-align: top;
}

.api-table thead th {
  background: var(--vp-c-bg-alt);
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 600;
}

.api-table tbody tr:last-child td {
  border-bottom: 0;
}

.api-table tbody tr:target {
  background: var(--vp-c-brand-soft);
}

.api-sig {
  width: 46%;
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  line-height: 1.55;
  overflow-wrap: anywhere;
}

.api-sig code {
  background: transparent;
  padding: 0;
  color: var(--vp-c-brand-1);
  font-size: 12px;
}

.api-desc {
  font-size: 13px;
  line-height: 1.6;
  color: var(--vp-c-text-1);
}

.api-empty {
  color: var(--vp-c-text-2);
  font-size: 13px;
}
</style>
