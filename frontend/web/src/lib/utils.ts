import { useEffect, useState } from 'react'
import { clsx, type ClassValue } from 'clsx'
import { twMerge } from 'tailwind-merge'

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}

/** `value` once it stopped changing for `ms`. */
export function useDebounced<T>(value: T, ms: number) {
  const [v, setV] = useState(value)
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms)
    return () => clearTimeout(t)
  }, [value, ms])
  return v
}

/** A team's main channel (the one a class opens with). */
export function mainChannel<T extends { original: string }>(channels: T[]): T | undefined {
  return channels.find((c) => c.original === 'General' || c.original === 'Allgemein') ?? channels[0]
}

/** Whether something is unfolded, kept in this browser under `tm-open:{key}`; `initial` until first changed. */
export function useStoredOpen(key: string, initial: boolean) {
  const item = `tm-open:${key}`
  const [open, setOpen] = useState(() => {
    const v = localStorage.getItem(item)
    return v === null ? initial : v === '1'
  })
  const set = (v: boolean) => {
    localStorage.setItem(item, v ? '1' : '0')
    setOpen(v)
  }
  return [open, set] as const
}

/** A text tab that switches a list's filter or a page's view; the chosen one is underlined. */
export const tabClass = (active: boolean) =>
  cn(
    'shrink-0 border-b-2 py-1 text-sm transition-colors',
    active ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground',
  )
