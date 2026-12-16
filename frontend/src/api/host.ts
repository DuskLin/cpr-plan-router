// @env browser
export interface PluginHost {
  version: number
  request: (input: { path: string, method: 'GET' | 'POST', contentType?: string, body?: string }) => Promise<{ status: number, contentType: string, body: ArrayBuffer }>
}
declare global {
  interface Window { readonly codexProxyPlugin?: PluginHost }
}
export function getHost() {
  const host = window.codexProxyPlugin
  if (!host || host.version !== 2)
    throw new Error('请从网关的插件管理页面打开')
  return host
}
