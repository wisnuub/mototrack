import { Capacitor } from '@capacitor/core'

/**
 * On the web the app is same-origin with the API (Vite proxies `/api` in dev),
 * but a native WebView serves from its own localhost origin, so a relative path
 * would resolve against the bundle instead of the server. The native build has
 * to be given an absolute URL at build time.
 */
const API_BASE =
  import.meta.env.VITE_API_URL ?? (Capacitor.isNativePlatform() ? '' : '/api')
const TOKEN_KEY = 'mototrack_token'

export function getToken(): string | null {
  return localStorage.getItem(TOKEN_KEY)
}

export function setToken(token: string) {
  localStorage.setItem(TOKEN_KEY, token)
}

export function clearToken() {
  localStorage.removeItem(TOKEN_KEY)
}

export async function apiFetch<T>(path: string, options: RequestInit = {}): Promise<T> {
  if (!API_BASE) {
    throw new Error('VITE_API_URL must be set when building the native app')
  }
  const token = getToken()
  const headers: Record<string, string> = { 'Content-Type': 'application/json', ...(options.headers as Record<string, string> | undefined) }
  if (token) headers.Authorization = `Bearer ${token}`

  const res = await fetch(`${API_BASE}${path}`, { ...options, headers })
  if (!res.ok) {
    const body = await res.json().catch(() => ({}))
    throw new Error(body.error ?? `Request failed: ${res.status}`)
  }
  if (res.status === 204) return undefined as T
  return res.json()
}
