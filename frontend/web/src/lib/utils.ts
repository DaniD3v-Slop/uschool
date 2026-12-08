import { useEffect, useState } from 'react'
import { clsx, type ClassValue } from 'clsx'
import { twMerge } from 'tailwind-merge'
import { useSetting } from './settings'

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

/** A team's default channel, the one it opens with: the first shown one, as the server puts General first. */
export function mainChannel<T extends { hidden: boolean }>(channels: T[]): T | undefined {
  return channels.find((c) => !c.hidden) ?? channels[0]
}

/** Whether something is unfolded, kept as setting `open:{key}`; `initial` until first changed. */
export const useStoredOpen = (key: string, initial: boolean) => useSetting(`open:${key}`, initial)

/** A text tab that switches a list's filter or a page's view; the chosen one is underlined. */
/** The box of a segmented control, as in a course's header; its buttons take `segmentClass`. */
export const SEGMENTS = 'flex shrink-0 rounded-lg bg-secondary p-0.5 text-sm'

export const segmentClass = (active: boolean) =>
  cn(
    'rounded-md px-3 py-1 transition-colors',
    active ? 'bg-background font-medium text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground',
  )

export const tabClass = (active: boolean) =>
  cn(
    'shrink-0 border-b-2 py-1 text-sm transition-colors',
    active ? 'border-primary text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground',
  )
