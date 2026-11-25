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
