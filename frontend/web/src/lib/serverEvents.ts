// The server's events (AI-written): refetches what its cache renewed in the background, answered from the cache, and
// keeps the search status current.
import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { q } from './query'
import type { Schemas } from './types'

type Status = Schemas['search.Status']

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
export function useServerEvents() {
  const qc = useQueryClient()
  useEffect(() => {
    const events = new EventSource('/api/v1/events')
    events.addEventListener('changed', (e) => {
      for (const key of SHOWN_IN[(e as MessageEvent<string>).data] ?? []) void qc.invalidateQueries({ queryKey: [key] })
    })
    events.addEventListener('search', (e) => {
      const key = q.searchStatus().queryKey
      const s = JSON.parse((e as MessageEvent<string>).data) as Status
      const before = qc.getQueryData(key)
      qc.setQueryData(key, s)
      // Newly read files bring hits.
      if (before && (before.read !== s.read || before.syncing !== s.syncing)) void qc.invalidateQueries({ queryKey: ['search'] })
    })
    return () => events.close()
  }, [qc])
}
