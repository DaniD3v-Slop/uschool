// Keyboard shortcuts (AI-written): pages register what they offer, one listener runs them, and `?` lists the ones
// the current page has. Keys are single keys (`n`), combos (`mod+k`, Ctrl or Cmd; `alt+1`) or sequences (`g t`).
import { useEffect, useRef, useSyncExternalStore } from 'react'
import { cn } from './utils'

export type Shortcut = { keys: string; label: string; group: string }

const active = new Map<number, Shortcut & { run: () => void }>()
const listeners = new Set<() => void>()
let next = 0
let snapshot: Shortcut[] = []

const changed = () => {
  snapshot = [...active.values()].map(({ keys, label, group }) => ({ keys, label, group }))
  for (const l of listeners) l()
}

type Options = { group?: string; enabled?: boolean }

/** Runs each item's `run` on its `keys` while the calling component is mounted and `enabled`. */
export function useShortcutList(items: { keys: string; label: string; run: () => void }[], { group = 'This page', enabled = true }: Options = {}) {
  const latest = useRef(items)
  latest.current = items
  const signature = items.map((i) => `${i.keys}\t${i.label}`).join('\n')
  useEffect(() => {
    if (!enabled) return
    const ids = latest.current.map(({ keys, label }, i) => {
      const id = next++
      active.set(id, { keys, label, group, run: () => latest.current[i]?.run() })
      return id
    })
    changed()
    return () => {
      for (const id of ids) active.delete(id)
      changed()
    }
  }, [signature, group, enabled])
}

export function useShortcut(keys: string, label: string, run: () => void, options?: Options) {
  useShortcutList([{ keys, label, run }], options)
}

export function useShortcuts() {
  return useSyncExternalStore(
    (l) => (listeners.add(l), () => listeners.delete(l)),
    () => snapshot,
  )
}

export const typing = (t: EventTarget | null) => t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))

/** The one key listener; mounted once by the app shell. */
export function useShortcutKeys() {
  useEffect(() => {
    let pending = ''
    let timer: ReturnType<typeof setTimeout> | undefined
    const find = (keys: string) => [...active.values()].findLast((s) => s.keys === keys)

    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || ['Shift', 'Control', 'Meta', 'Alt'].includes(e.key)) return
      const mod = e.ctrlKey || e.metaKey
      if (!mod && !e.altKey && typing(e.target)) return
      // Alt goes by the physical key: on a Mac, Option+1 types "¡"
      const alt = e.altKey && !mod && /^(Digit|Key)(.)$/.exec(e.code)
      if (e.altKey && !alt) return
      const key = alt ? `alt+${alt[2].toLowerCase()}` : mod ? `mod+${e.key.toLowerCase()}` : e.key
      const sequence = pending && `${pending} ${key}`
      pending = ''
      clearTimeout(timer)

      const hit = (sequence && find(sequence)) || find(key)
      if (hit) {
        e.preventDefault()
        hit.run()
      } else if ([...active.values()].some((s) => s.keys.startsWith(`${key} `))) {
        e.preventDefault()
        pending = key
        timer = setTimeout(() => (pending = ''), 1500)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
}

const mac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)

/** Shows keys as they are pressed, e.g. `g t` as two keys one after the other. */
export function Kbd({ keys, className }: { keys: string; className?: string }) {
  return (
    <span className={cn('inline-flex items-center gap-0.5', className)}>
      {keys.split(' ').map((k, i) => (
        <kbd key={i} className="min-w-5 rounded-sm border border-border bg-muted px-1 text-center font-mono text-[11px] leading-4 text-muted-foreground">
          {k
            .replace('mod+', mac ? '⌘' : 'Ctrl+')
            .replace('alt+', mac ? '⌥' : 'Alt+')
            .replace(/^Escape$/, 'Esc')
            .replace(/^ArrowLeft$/, '←')
            .replace(/^ArrowRight$/, '→')}
        </kbd>
      ))}
    </span>
  )
}
