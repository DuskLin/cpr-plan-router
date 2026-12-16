// @env browser
import type { PluginHost } from '@/api/host'
import type { Snapshot } from '@/api/modules/models'
import { applyTheme, createTheme } from '@codex-proxy/ui/theme'

export function installPreviewHost() {
  if (!import.meta.env.DEV || window.codexProxyPlugin)
    return false
  const query = new URLSearchParams(location.search)
  applyTheme(document.documentElement, createTheme({
    scheme: query.has('dark')
      ? 'dark'
      : 'light',
  }))
  let snapshot: Snapshot = JSON.parse(sessionStorage.getItem('preview-policies') ?? 'null') ?? { version: null, models: null }
  const host: PluginHost = {
    version: 2,
    async request({ method, path, body }) {
      let status = 200
      let result: unknown = snapshot
      if (path === 'api/accounts') {
        result = {
          accounts: query.has('manual')
            ? []
            : [
                { id: 'demo', name: '示例', provider: 'openai' },
              ],
        }
      }
      if (path === 'api/catalog') {
        result = {
          models: [
            'atlas-pro',
            'atlas-max',
            'swift-code',
            'swift-mini',
            'nova-code',
          ],
        }
      }
      if (path === 'api/settings' && method === 'POST') {
        const next = JSON.parse(body!) as Snapshot
        if (next.version !== snapshot.version || query.has('conflict')) {
          status = 409
          result = {
            error: { message: '其他页面已更改模型，请重新加载后再保存' },
          }
        }
        else {
          snapshot = { ...next, version: (snapshot.version ?? 0) + 1 }
          sessionStorage.setItem('preview-policies', JSON.stringify(snapshot))
          result = snapshot
        }
      }
      return { status, contentType: 'application/json', body: new TextEncoder().encode(JSON.stringify(result)).buffer }
    },
  }
  Object.defineProperty(window, 'codexProxyPlugin', { value: host })
  return true
}
