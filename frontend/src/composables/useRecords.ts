// @env browser
import type { Ref } from 'vue'
import type { ClientKey } from '@/api/modules/models'
import type { RecordStats, RequestRow } from '@/api/modules/records'
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue'
import { keys } from '@/api/modules/models'
import { records } from '@/api/modules/records'

export function useRecords(interval: Ref<string>) {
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
  const stats = shallowRef<RecordStats>()
  const total = shallowRef(0)
  const loading = shallowRef(false)
  const polling = shallowRef(false)
  const error = shallowRef('')
  const keyError = shallowRef(false)
  let revision = 0
  let searchTimer: ReturnType<typeof setTimeout> | undefined
  let refreshTimer: ReturnType<typeof setTimeout> | undefined

  // 每次查询结束后重新计时，慢查询和搜索输入期间不启动下一轮
  function schedule() {
    clearTimeout(refreshTimer)
    if (document.hidden || !Number(interval.value) || loading.value || polling.value || searchTimer !== undefined)
      return
    refreshTimer = setTimeout(load, Number(interval.value) * 1000, page.value, true)
  }

  async function load(target = page.value, background = false) {
    clearTimeout(refreshTimer)
    clearTimeout(searchTimer)
    searchTimer = undefined
    const current = ++revision
    loading.value = !background
    polling.value = background
    if (!background)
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
      error.value = ''
      items.value = result.items
      total.value = result.total
      stats.value = result.stats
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
      stats.value = undefined
    }
    finally {
      if (current === revision) {
        loading.value = false
        polling.value = false
        schedule()
      }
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
  watch(interval, schedule)
  watch([mode, client, size], () => load(1))
  watch(search, () => {
    ++revision
    clearTimeout(refreshTimer)
    clearTimeout(searchTimer)
    searchTimer = setTimeout(load, 300, 1)
  })
  onMounted(() => {
    document.addEventListener('visibilitychange', schedule)
    void refresh()
  })
  onUnmounted(() => {
    ++revision
    document.removeEventListener('visibilitychange', schedule)
    clearTimeout(searchTimer)
    clearTimeout(refreshTimer)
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
    stats,
    missed,
    loading,
    polling,
    error,
    keyError,
    load,
    refresh,
  }
}
