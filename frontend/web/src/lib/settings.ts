// What the website remembers for the user, kept on the server (`/api/v1/settings`), not in this browser.
import { queryOptions, useQuery } from '@tanstack/react-query'
import { request } from './api'
import { queryClient } from './query'

type Settings = Record<string, unknown>

/** What older versions kept in the browser, by setting; moved to the server once, then removed. Flags were '1' or '0'. */
const OLD: [RegExp, (m: RegExpExecArray) => string, boolean][] = [
  [/^nav:order$/, (m) => m[0], false],
  [/^nav:wide$/, (m) => m[0], true],
  [/^course:last$/, (m) => m[0], false],
  [/^books:(last|zoom|page:\d+)$/, (m) => m[0], false],
  [/^tm-open:(moodle-(?:section|module):\d+)$/, (m) => `open:${m[1]}`, true],
  [/^tm-class-panel$/, () => 'class-panel', true],
]

/** JSON, or the plain string a course id was kept as. */
function parsed(raw: string): unknown {
  try {
    return JSON.parse(raw)
  } catch {
    return raw
  }
}

async function load(): Promise<Settings> {
  const settings = await request<Settings>('/api/v1/settings')
  for (const k of Object.keys(localStorage)) {
    const raw = localStorage.getItem(k)
    for (const [re, name, flag] of OLD) {
      const m = re.exec(k)
      if (!m || raw === null || name(m) in settings) continue
      const value = flag ? raw === '1' : parsed(raw)
      settings[name(m)] = value
      send(name(m), value)
    }
    localStorage.removeItem(k)
  }
  return settings
}

export const settingsQ = queryOptions({ queryKey: ['settings'], queryFn: load, staleTime: Infinity, gcTime: Infinity })

/** A setting as last loaded or set; undefined before the settings loaded or when it was never set. */
export function setting<T>(key: string): T | undefined {
  return queryClient.getQueryData(settingsQ.queryKey)?.[key] as T | undefined
}

/** A setting, `initial` until first set. */
export function useSetting<T>(key: string, initial: T): [T, (v: T) => void] {
  const data = useQuery(settingsQ).data
  const value = data && key in data ? (data[key] as T) : initial
  return [value, (v: T) => saveSetting(key, v)]
}

const pending = new Map<string, { value: unknown; timer: number }>()

function send(key: string, value: unknown, keepalive = false) {
  const init = { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(value ?? null), keepalive }
  void request<void>(`/api/v1/settings/${encodeURIComponent(key)}`, init).catch(() => {})
}

/** Shows the new value at once; the server gets it a second later, so a scrolled book sends its last page only. */
export function saveSetting(key: string, value: unknown) {
  queryClient.setQueryData(settingsQ.queryKey, (d) => ({ ...d, [key]: value }))
  clearTimeout(pending.get(key)?.timer)
  const timer = window.setTimeout(() => {
    pending.delete(key)
    send(key, value)
  }, 1000)
  pending.set(key, { value, timer })
}

// a closing tab sends what is still waiting
addEventListener('pagehide', () => {
  for (const [key, { value, timer }] of pending) {
    clearTimeout(timer)
    send(key, value, true)
  }
  pending.clear()
})
