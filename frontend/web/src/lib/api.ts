import type { UntisLogin } from './absences'
import type { MoodleLogin } from './moodle'
import type { MailFile, MailMode, MailPage, MailThread, AssignmentDetail, ChannelFolder, Chat, Course, DeviceLogin, Folder, Me, MessagePage, Page, Person, Resource, Task, Team } from './types'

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
export type Service = 'microsoft' | 'untis' | 'moodle' | 'digi4school'

/** Each service's stored login, never its password. */
export type Connections = {
  microsoft: { connected: boolean; device: DeviceLogin | null }
  untis: UntisLogin
  moodle: MoodleLogin
  digi4school: { connected: boolean; user: string; blocked: boolean }
}

/** The lists that take an own name, a hidden flag and an own order. */
export type PrefKind = 'channel' | 'chat' | 'course' | 'book' | 'person'

const put = (path: string, body: unknown) =>
  request<void>(path, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })

type AuthHandler = (code: 'login_required' | 'not_connected') => void
let authHandler: AuthHandler = () => {}
/** Installed at startup: redirects to /login or /connect. */
export function setAuthHandler(h: AuthHandler) {
  authHandler = h
}

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let res: Response
  try {
    res = await fetch(path, { credentials: 'same-origin', ...init })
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
  if (res.status === 204) return undefined as T
  const text = await res.text()
  return (text ? JSON.parse(text) : undefined) as T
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
  me: () => request<{ connections: Connections }>('/api/v1/me'),
  /** Stores a login once the service accepted it. */
  connect: (service: Exclude<Service, 'microsoft'>, login: object) => put(`/api/v1/connections/${service}`, login),
  disconnect: (service: Service) => request<void>(`/api/v1/connections/${service}`, { method: 'DELETE' }),
  msDevice: () => post<DeviceLogin>('/api/v1/connections/microsoft/device'),
  msDeviceState: () => request<DeviceLogin>('/api/v1/connections/microsoft/device'),
  msMe: () => request<Me>('/api/v1/microsoft/me'),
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
  mailUnread: () => request<{ count: number }>('/api/v1/microsoft/mail/unread'),
  mailCompose: (m: { mode: MailMode; id?: string; to: string[]; cc: string[]; subject: string; html: string; files: MailFile[] }) =>
    post('/api/v1/microsoft/mail/compose', m),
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
