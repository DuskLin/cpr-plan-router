import type { ClientKey } from '@/api/modules/models'
import type { RequestRow } from '@/api/modules/records'
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue'
import { keys } from '@/api/modules/models'
import { records } from '@/api/modules/records'

export function useRecords() {
  const mode = shallowRef('all')
  const client = shallowRef<string>()
  const search = shallowRef('')
  const clients = shallowRef<ClientKey[]>([])
  const names = computed(() => new Map(clients.value.map(k => [k.id, k.name || k.id])))
  const options = computed(() => clients.value.map(k => ({ value: k.id, label: k.name || k.id, description: k.id })))
  const items = shallowRef<RequestRow[]>([])
  const missed = shallowRef(0)
  const page = shallowRef(1)
  const size = shallowRef(10)
  const total = shallowRef(0)
  const loading = shallowRef(false)
  const error = shallowRef('')
  const keyError = shallowRef(false)
  let revision = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  async function load(target = page.value) {
    clearTimeout(timer)
    const current = ++revision
    loading.value = true
    error.value = ''
    try {
      const result = await records({
        page: target,
        pageSize: size.value,
        plan: mode.value === 'all'
          ? null
          : mode.value === 'plan',
        clientKeyId: client.value || null,
        search: search.value.trim(),
      })
      if (current !== revision)
        return
      items.value = result.items
      total.value = result.total
      page.value = result.page
      missed.value = result.missedUpdates
    }
    catch (e) {
      if (current !== revision)
        return
      error.value = e instanceof Error
        ? e.message
        : '请求记录加载失败，请重试'
      items.value = []
      total.value = 0
    }
    finally {
      if (current === revision)
        loading.value = false
    }
  }
  async function refresh() {
    void load()
    try {
      clients.value = await keys()
      keyError.value = false
    }
    catch { keyError.value = true }
  }
  watch([mode, client, size], () => load(1))
  watch(search, () => {
    ++revision
    clearTimeout(timer)
    timer = setTimeout(load, 300, 1)
  })
  onMounted(refresh)
  onUnmounted(() => {
    ++revision
    clearTimeout(timer)
  })
  return {
    mode,
    client,
    search,
    options,
    names,
    items,
    page,
    size,
    total,
    missed,
    loading,
    error,
    keyError,
    load,
    refresh,
  }
}
