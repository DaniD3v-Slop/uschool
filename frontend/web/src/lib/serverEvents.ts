// The server's events (AI-written): keeps the search status and the chats current.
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
    events.addEventListener('chats', (e) => {
      const ids = JSON.parse((e as MessageEvent<string>).data) as string[]
      void qc.invalidateQueries({ queryKey: q.chats().queryKey })
      for (const id of ids) void qc.invalidateQueries({ queryKey: q.messages(id).queryKey })
    })
    return () => events.close()
  }, [qc])
}
