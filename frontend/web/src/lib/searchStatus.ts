import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { q } from './query'
import type { Schemas } from './types'

type Status = Schemas['search.Status']

/** Files are being read or texts embedded. */
export const indexing = (s?: Status) => !!s && (s.syncing || (s.embedded ?? 0) < (s.texts ?? 0))

/** Keeps the search status current from the server's events; mounted once, in the app shell. */
export function useSearchStatusEvents() {
  const qc = useQueryClient()
  useEffect(() => {
    const key = q.searchStatus().queryKey
    const events = new EventSource('/api/v1/search/status/events')
    events.addEventListener('status', (e) => {
      const s = JSON.parse((e as MessageEvent<string>).data) as Status
      const before = qc.getQueryData(key)
      qc.setQueryData(key, s)
      // Newly read files bring hits.
      if (before && (before.read !== s.read || before.syncing !== s.syncing)) void qc.invalidateQueries({ queryKey: ['search'] })
    })
    return () => events.close()
  }, [qc])
}
