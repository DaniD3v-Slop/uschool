import { QueryCache, QueryClient, infiniteQueryOptions, queryOptions, type InfiniteData, type Query } from '@tanstack/react-query'
import { useSyncExternalStore } from 'react'
import { api, ApiError, fetchAnew, renew, staleness } from './api'

export const queryClient = new QueryClient({
  queryCache: new QueryCache({ onSuccess: (data, query) => void renewStale(data, query) }),
  defaultOptions: {
    queries: {
      staleTime: 30_000,
      retry: (n, e) => !(e instanceof ApiError && [400, 401, 404, 409].includes(e.status)) && n < 2,
    },
  },
})

/** Swaps in new answers for those the server read from a stale cache entry, page by page for paged lists. */
async function renewStale(data: unknown, query: Query<unknown, unknown>) {
  const paged = data as InfiniteData<unknown> | undefined
  const parts = Array.isArray(paged?.pages) && Array.isArray(paged.pageParams) ? paged.pages : [data]
  if (!parts.some(staleness)) return

  const renewed = await Promise.all(
    parts.map((part) => {
      const s = staleness(part)
      return s ? renew(s.path, s.tag).catch(() => undefined) : undefined
    }),
  )
  // A newer fetch wins over this renewal.
  if (renewed.every((r) => r === undefined) || query.state.data !== data) return
  const next = parts.map((part, i) => renewed[i] ?? part)
  queryClient.setQueryData(query.queryKey, parts === paged?.pages ? { ...paged, pages: next } : next[0])
}

let reloads = 0
const reloadListeners = new Set<() => void>()
const notifyReload = () => reloadListeners.forEach((f) => f())

/** Fetches what is on screen again from the school's services, past the server's cache. */
export async function reload() {
  reloads++
  notifyReload()
  try {
    return await fetchAnew(() => queryClient.refetchQueries({ type: 'active' }))
  } finally {
    reloads--
    notifyReload()
  }
}

/** Whether a `reload` is running, from whichever key, gesture or button started it. */
export const useReloading = () =>
  useSyncExternalStore(
    (f) => {
      reloadListeners.add(f)
      return () => reloadListeners.delete(f)
    },
    () => reloads > 0,
  )

export const q = {
  me: () => queryOptions({ queryKey: ['me'], queryFn: api.me, staleTime: 5 * 60_000 }),
  msMe: () => queryOptions({ queryKey: ['ms-me'], queryFn: api.msMe, staleTime: 5 * 60_000 }),
  grants: () => queryOptions({ queryKey: ['grants'], queryFn: api.grants }),
  sessions: () => queryOptions({ queryKey: ['sessions'], queryFn: api.sessions }),
  // Both kept current by useServerEvents.
  chats: () => queryOptions({ queryKey: ['chats'], queryFn: api.chats }),
  messages: (id: string) => queryOptions({ queryKey: ['messages', id], queryFn: () => api.messages(id) }),
  people: (term: string) => queryOptions({ queryKey: ['people', term], queryFn: () => api.people(term), staleTime: 60_000 }),
  teams: () => queryOptions({ queryKey: ['teams'], queryFn: api.teams, staleTime: 10 * 60_000 }),
  channelFiles: (teamId: string, channelId: string) =>
    queryOptions({ queryKey: ['files', teamId, channelId], queryFn: () => api.channelFiles(teamId, channelId), staleTime: 60_000 }),
  folder: (id: string) => queryOptions({ queryKey: ['folder', id], queryFn: () => api.folder(id), staleTime: 60_000 }),
  mailList: (folder: string, search: string) =>
    infiniteQueryOptions({
      queryKey: ['mail', folder, search],
      queryFn: ({ pageParam }) => api.mailList(folder, search, pageParam || undefined),
      initialPageParam: '',
      getNextPageParam: (last) => last.cursor ?? undefined,
      refetchInterval: 60_000,
      // searching keeps the list on screen until the result is there (not across folders)
      placeholderData: (prev, prevQuery) => (prevQuery?.queryKey[1] === folder ? prev : undefined),
    }),
  search: (term: string, scope: { course?: string; subject?: number } = {}) =>
    infiniteQueryOptions({
      queryKey: ['search', term, scope.course, scope.subject],
      queryFn: ({ pageParam }) => api.search(term, pageParam, scope),
      initialPageParam: 0,
      getNextPageParam: (last) => last.next ?? undefined,
      enabled: term.trim().length >= 2,
      staleTime: 60_000,
      placeholderData: (prev) => prev,
    }),
  // Kept current by useServerEvents.
  searchStatus: () => queryOptions({ queryKey: ['search-status'], queryFn: api.searchStatus, staleTime: Infinity }),
  mailUnread: () => queryOptions({ queryKey: ['mail-unread'], queryFn: api.mailUnread, refetchInterval: 60_000 }),
  mailThread: (id: string) => queryOptions({ queryKey: ['mail-thread', id], queryFn: () => api.mailThread(id), staleTime: 5 * 60_000 }),
  courses: () => queryOptions({ queryKey: ['courses'], queryFn: api.courses, staleTime: 5 * 60_000 }),
  tasks: () => queryOptions({ queryKey: ['tasks'], queryFn: api.tasks, staleTime: 5 * 60_000 }),
  assignment: (classId: string, id: string) =>
    queryOptions({ queryKey: ['assignment', classId, id], queryFn: () => api.assignment(classId, id) }),
}
