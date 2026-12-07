import type { MailMode, MailPage, MailThread, AssignmentDetail, ChannelFolder, Chat, Course, DeviceLogin, Folder, Me, MessagePage, Page, Person, Resource, Schemas, Task, Team } from './types'

export class ApiError extends Error {
  status: number
  code: string
  /** The school service the error comes from or is about, such as `microsoft` or `moodle`. */
  service?: string
  constructor(status: number, code: string, detail?: string, service?: string) {
    super(detail || code)
    this.status = status
    this.code = code
    this.service = service
  }
}

/** The school services a user connects; error `service` fields use the same names. */
export type Service = Schemas['Service']

/** Each service's stored login, never its password. */
export type Connections = Schemas['Connections']

/** What an app connected to the MCP may do. */
export type Scope = Schemas['oauth.Scope']

/** The parts of the school accounts an app may read, each kind on its own, and change: send, edit and delete alike. */
export const AREAS: { label: string; reads: Scope[]; write?: Scope }[] = [
  { label: 'Classwork', reads: ['tasks', 'courses', 'files', 'choices'], write: 'classwork_write' },
  { label: 'Chats', reads: ['chats', 'messages', 'people'], write: 'chats_write' },
  { label: 'Mail', reads: ['mail'], write: 'mail_write' },
  { label: 'Absences', reads: ['absences'], write: 'absences_write' },
  { label: 'Books', reads: ['books'] },
  { label: 'Everything', reads: [], write: 'app' },
]

export const SCOPE_TEXT: Record<Scope, string> = {
  tasks: 'Assignments',
  courses: 'Teams and courses',
  files: 'Files',
  choices: 'Moodle choices',
  chats: 'Chat list',
  messages: 'Messages',
  people: 'People at school',
  mail: 'Mail',
  absences: 'Absences',
  books: 'School books',
  classwork_write: 'Hand in files, turn in and answer choices',
  chats_write: 'Send, edit and delete messages',
  mail_write: 'Send mail',
  absences_write: 'Write excuse reasons',
  app: 'Everything the website can do (the uschool Android app)',
}

/** Scopes that act on the school accounts; the rest only read. */
export const WRITE_SCOPES = new Set<Scope>(AREAS.flatMap((a) => (a.write ? [a.write] : [])))

/** Every scope, reads first. */
export const SCOPES: Scope[] = [...AREAS.flatMap((a) => a.reads), ...WRITE_SCOPES]

/** The areas these scopes reach, such as "Classwork (write), Mail". */
export const scopeSummary = (scopes: Scope[]) =>
  AREAS.filter((a) => [...a.reads, a.write].some((s) => s && scopes.includes(s)))
    .map((a) => (a.reads.length && a.write && scopes.includes(a.write) ? `${a.label} (write)` : a.label))
    .join(', ')

/** The lists that take an own name, a hidden flag and an own order. */
export type PrefKind = 'channel' | 'chat' | 'course' | 'book' | 'person' | 'task'

const put = (path: string, body: unknown) =>
  request<void>(path, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })

type AuthHandler = (code: 'login_required' | 'not_connected') => void
let authHandler: AuthHandler = () => {}
/** Installed at startup: redirects to /login or /connect. */
export function setAuthHandler(h: AuthHandler) {
  authHandler = h
}

// While above zero, requests ask the server to fetch anew instead of answering from its cache.
let anew = 0

export async function fetchAnew<T>(run: () => Promise<T>): Promise<T> {
  anew++
  try {
    return await run()
  } finally {
    anew--
  }
}

// Answers the server read from a cache entry older than its kind allows, with what renews them.
const stale = new WeakMap<object, { path: string; tag: string }>()

/** How to renew `data` when the server answered it from a stale cache entry. */
export const staleness = (data: unknown) => (data !== null && typeof data === 'object' ? stale.get(data) : undefined)

/** A new answer from the school service, or `undefined` when it equals the one tagged `tag`. */
export const renew = <T>(path: string, tag: string) =>
  request<T | undefined>(path, { headers: { 'Cache-Control': 'no-cache', 'If-None-Match': tag } })

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let res: Response
  const headers = new Headers(init?.headers)
  if (anew) headers.set('Cache-Control', 'no-cache')
  try {
    // The server's Age and ETag drive renewal, so the browser's own cache stays out of it.
    res = await fetch(path, { credentials: 'same-origin', cache: 'no-store', ...init, headers })
  } catch (e) {
    if (e instanceof DOMException && e.name === 'AbortError') throw e
    throw new ApiError(0, 'network', 'Offline')
  }
  if (!res.ok) {
    let code = 'http_' + res.status
    let detail: string | undefined
    let service: string | undefined
    try {
      const body = (await res.json()) as { error?: string; detail?: string; service?: string }
      if (body.error) code = body.error
      detail = body.detail
      service = body.service
    } catch {
      /* not json */
    }
    if (res.status === 401 && code === 'login_required') authHandler('login_required')
    else if (code === 'not_connected' && service === 'microsoft') authHandler('not_connected')
    throw new ApiError(res.status, code, detail, service)
  }
  if (res.status === 204 || res.status === 304) return undefined as T
  const text = await res.text()
  const data: unknown = text ? JSON.parse(text) : undefined

  const tag = res.headers.get('ETag')
  const maxAge = /max-age=(\d+)/.exec(res.headers.get('Cache-Control') ?? '')
  if (tag && maxAge && Number(res.headers.get('Age')) > Number(maxAge[1]) && data !== null && typeof data === 'object') {
    stale.set(data, { path, tag })
  }
  return data as T
}

export function post<T = void>(path: string, body?: unknown): Promise<T> {
  return request<T>(path, {
    method: 'POST',
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
}

const enc = encodeURIComponent

/** Asks for an answer read from the school service instead of the server's cache. */
export const fresh: RequestInit = { headers: { 'Cache-Control': 'no-cache' } }

/** Opens a file of any service by its file id; `web` goes to its Office page (Teams files only). */
export const fileUrl = (id: string, open?: 'download' | 'web') => `/api/v1/files/${enc(id)}${open ? `?${open}=true` : ''}`

export const api = {
  me: () => request<{ account: Schemas['Account']; connections: Connections }>('/api/v1/me'),
  /** Ends this session; `to` is the IdP's sign-out page, or `/`. */
  logout: () => post<{ to: string }>('/auth/logout'),
  deleteAccount: () => request<void>('/api/v1/me', { method: 'DELETE' }),
  sessions: () => request<Schemas['SessionInfo'][]>('/api/v1/sessions'),
  schools: (q: string) => request<Schemas['untis.Schools']>(`/api/v1/untis/schools?q=${enc(q)}`),
  endSession: (id: number) => request<void>(`/api/v1/sessions/${id}`, { method: 'DELETE' }),
  endOtherSessions: () => request<void>('/api/v1/sessions', { method: 'DELETE' }),
  /** Stores a login once the service accepted it. */
  connect: (service: Exclude<Service, 'microsoft'>, login: object) => put(`/api/v1/connections/${service}`, login),
  disconnect: (service: Service) => request<void>(`/api/v1/connections/${service}`, { method: 'DELETE' }),
  msDevice: () => post<DeviceLogin>('/api/v1/connections/microsoft/device'),
  msMe: () => request<Me>('/api/v1/microsoft/me'),
  oauthRequest: (id: string) => request<Schemas['oauth.Request']>(`/api/v1/oauth/requests/${enc(id)}`),
  oauthAllow: (id: string, scopes: Scope[]) => post<Schemas['oauth.Answer']>(`/api/v1/oauth/requests/${enc(id)}`, { scopes }),
  oauthDeny: (id: string) => request<Schemas['oauth.Answer']>(`/api/v1/oauth/requests/${enc(id)}`, { method: 'DELETE' }),
  searchStatus: () => request<Schemas['search.Status']>('/api/v1/search/status'),
  search: (q: string, cursor?: number, scope: { course?: string; subject?: number } = {}) =>
    request<Schemas['search.Found']>(
      `/api/v1/search?q=${enc(q)}${cursor ? `&cursor=${cursor}` : ''}${scope.course ? `&course=${enc(scope.course)}` : ''}${scope.subject ? `&subject=${scope.subject}` : ''}`,
    ),
  grants: () => request<Schemas['oauth.Grant'][]>('/api/v1/oauth/grants'),
  changeGrant: (id: number, scopes: Scope[]) => put(`/api/v1/oauth/grants/${id}`, { scopes }),
  endGrant: (id: number) => request<void>(`/api/v1/oauth/grants/${id}`, { method: 'DELETE' }),
  chats: () => request<Chat[]>('/api/v1/microsoft/chats'),
  messages: (id: string, cursor?: string) =>
    request<MessagePage>(`/api/v1/microsoft/chats/${enc(id)}/messages${cursor ? `?cursor=${enc(cursor)}` : ''}`),
  send: (id: string, text: string) => post<{ id: string; clientId: string }>(`/api/v1/microsoft/chats/${enc(id)}/messages`, { text }),
  editMessage: (id: string, messageId: string, text: string) =>
    put(`/api/v1/microsoft/chats/${enc(id)}/messages/${enc(messageId)}`, { text }),
  deleteMessage: (id: string, messageId: string) =>
    request<void>(`/api/v1/microsoft/chats/${enc(id)}/messages/${enc(messageId)}`, { method: 'DELETE' }),
  markRead: (id: string, messageId: string) => post(`/api/v1/microsoft/chats/${enc(id)}/read`, { messageId }),
  /** The one-to-one chat with one person (the existing one if there is), else a new group chat. */
  openChat: (members: string[]) => post<{ id: string }>('/api/v1/microsoft/chats', { members }),
  /** The school directory and recent contacts, from 2 characters. */
  people: (q: string) => request<Person[]>(`/api/v1/microsoft/people?q=${enc(q)}`),
  teams: () => request<Team[]>('/api/v1/microsoft/teams'),
  mailList: (folder: string, q: string, cursor?: string) =>
    request<MailPage>(`/api/v1/microsoft/mail?folder=${folder}${q ? `&q=${enc(q)}` : ''}${cursor ? `&cursor=${enc(cursor)}` : ''}`),
  /** The whole conversation of a mail, oldest first. Marks its unread mails read. */
  mailThread: (id: string) => request<MailThread>(`/api/v1/microsoft/mail/${enc(id)}/thread`),
  /** Marks a mail read or unread or moves it, without opening it. */
  mailChange: (id: string, change: Schemas['microsoft.MailChange']) =>
    request<void>(`/api/v1/microsoft/mail/${enc(id)}`, { method: 'PATCH', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) }),
  mailUnread: () => request<{ count: number }>('/api/v1/microsoft/mail/unread'),
  /** `files` are upload ids. */
  mailCompose: (m: { mode: MailMode; id?: string; to: string[]; cc: string[]; subject: string; html: string; files: string[] }) =>
    post('/api/v1/microsoft/mail/compose', m),
  /** A file for a Moodle change or a mail, which then names it by the returned id. */
  upload: (file: File) =>
    request<Schemas['uploads.Upload']>(`/api/v1/uploads?name=${enc(file.name || 'file')}`, {
      method: 'POST',
      headers: { 'Content-Type': file.type || 'application/octet-stream' },
      body: file,
    }),
  /** Own name (null = the service's again) and hidden flag of a list item. */
  setPref: (kind: PrefKind, id: string, p: { name?: string | null; hidden?: boolean }) => put(`/api/v1/prefs/${kind}/${enc(id)}`, p),
  /** These items first, in this order; the rest keep their place. */
  setOrder: (kind: PrefKind, order: string[]) => put(`/api/v1/prefs/${kind}`, { order }),
  channelFiles: (teamId: string, channelId: string) =>
    request<ChannelFolder>(`/api/v1/microsoft/teams/${enc(teamId)}/channels/${enc(channelId)}/files`),
  folder: (id: string) => request<Folder>(`/api/v1/files/${enc(id)}/children`),
  tasks: () => request<Page<Task>>('/api/v1/tasks'),
  courses: () => request<Page<Course>>('/api/v1/courses'),
  assignment: (classId: string, id: string) => request<AssignmentDetail>(`/api/v1/microsoft/assignments/${enc(classId)}/${enc(id)}`),
  uploadWork: (classId: string, id: string, file: File) =>
    request<Resource>(`/api/v1/microsoft/assignments/${enc(classId)}/${enc(id)}/files?name=${enc(file.name)}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/octet-stream' },
      body: file,
    }),
  removeWork: (classId: string, id: string, rid: string) =>
    request<void>(`/api/v1/microsoft/assignments/${enc(classId)}/${enc(id)}/files/${enc(rid)}`, { method: 'DELETE' }),
  turnIn: (classId: string, id: string) => post(`/api/v1/microsoft/assignments/${enc(classId)}/${enc(id)}/turn-in`),
  undoTurnIn: (classId: string, id: string) => post(`/api/v1/microsoft/assignments/${enc(classId)}/${enc(id)}/undo-turn-in`),
}

export function errorText(e: unknown): string {
  if (e instanceof ApiError) return e.code === 'network' ? 'Offline' : e.message
  return 'Something went wrong'
}
