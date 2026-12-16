import type { Account } from '@/api/modules/models'
import { computed, onMounted, shallowRef, watch } from 'vue'
import { accounts, catalog } from '@/api/modules/models'

export function useCatalog() {
  const sources = shallowRef<Account[]>([])
  const selected = shallowRef<string>()
  const models = shallowRef<string[]>([])
  const loading = shallowRef(false)
  const warning = shallowRef('')
  const options = computed(() => sources.value.map(a => ({ value: a.id, label: `${a.name} · ${a.provider}` })))
  onMounted(async () => {
    try {
      sources.value = await accounts()
      selected.value = sources.value[0]?.id
      if (!selected.value)
        warning.value = '没有可用的目录账号，请直接输入模型 ID'
    }
    catch {
      warning.value = '账号列表加载失败，请直接输入模型 ID'
    }
  })
  watch(selected, async (id, _, onCleanup) => {
    if (!id)
      return
    let current = true
    onCleanup(() => {
      current = false
    })
    loading.value = true
    warning.value = ''
    models.value = []
    try {
      const ids = await catalog(id)
      if (current) {
        models.value = ids
        if (!ids.length)
          warning.value = '目录暂无模型，请直接输入模型 ID'
      }
    }
    catch {
      if (current)
        warning.value = '模型目录加载失败，请直接输入模型 ID'
    }
    finally {
      if (current)
        loading.value = false
    }
  })
  return {
    options,
    selected,
    models,
    loading,
    warning,
  }
}
