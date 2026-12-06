// The server's events (AI-written): keeps the search status current.
import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { q } from './query'
import type { Schemas } from './types'

type Status = Schemas['search.Status']

/** Mounted once, in the app shell. */
export function useServerEvents() {
  const qc = useQueryClient()
  useEffect(() => {
    const events = new EventSource('/api/v1/events')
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
