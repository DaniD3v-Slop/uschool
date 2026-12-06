// Refetches what the server's cache renewed in the background (AI-written); the refetch is answered from the cache.
import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'

const SHOWN_IN: Record<string, string[]> = {
  'microsoft:me': ['ms-me'],
  'microsoft:teams': ['teams', 'courses', 'subjects'],
  'microsoft:mail': ['mail'],
  'microsoft:assignments': ['tasks'],
  'moodle:courses': ['courses', 'subjects'],
  'moodle:tasks': ['tasks'],
  'untis:week': ['untis-week'],
  'untis:elements': ['untis-elements'],
}

/** Mounted once, in the app shell. */
export function useCacheEvents() {
  const qc = useQueryClient()
  useEffect(() => {
    const events = new EventSource('/api/v1/cache/events')
    events.addEventListener('changed', (e) => {
      for (const key of SHOWN_IN[(e as MessageEvent<string>).data] ?? []) void qc.invalidateQueries({ queryKey: [key] })
    })
    return () => events.close()
  }, [qc])
}
