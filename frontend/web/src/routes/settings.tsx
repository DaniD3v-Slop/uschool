import { useState } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronRight } from 'lucide-react'
import { toast } from 'sonner'
import { Avatar } from '@/components/Avatar'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { api, errorText, SCOPE_TEXT, SCOPES, WRITE_SCOPES, type Scope, type Service } from '@/lib/api'
import { shortTime } from '@/lib/format'
import { forgetMoodle } from '@/lib/moodle'
import { q, queryClient } from '@/lib/query'
import { cn, useDebounced } from '@/lib/utils'

export function SettingsPage() {
  const signedIn = useQuery({ ...q.me(), select: (m) => !!(m.account.name || m.account.email) }).data
  const [perm, setPerm] = useState(typeof Notification === 'undefined' ? 'denied' : Notification.permission)

  return (
    <div className="tm-scroll mx-auto h-full max-w-xl overflow-y-auto p-3 md:p-6">
      <h1 className="mb-4 px-1 text-xl font-semibold">Settings</h1>
      {signedIn && (
        <Group title="Account">
          <Account />
          <Devices />
          <DeleteAccount />
        </Group>
      )}
      <Group title="School accounts">
        <Microsoft />
        {LOGINS.map((l) => (
          <LoginCard key={l.service} {...l} />
        ))}
      </Group>
      <ConnectedApps />
      <SearchIndex />
      <Group title="This browser">
        <div className="flex items-center gap-3 p-4">
          <span className="min-w-0 flex-1">
            <span className="block font-medium">Notifications</span>
            <span className="block text-sm text-muted-foreground">New chat messages</span>
          </span>
          {perm === 'granted' ? (
            <span className="text-sm text-muted-foreground">On</span>
          ) : (
            <Button size="sm" disabled={perm === 'denied'} onClick={() => void Notification.requestPermission().then(setPerm)}>
              {perm === 'denied' ? 'Blocked' : 'Turn on'}
            </Button>
          )}
        </div>
      </Group>
    </div>
  )
}

/** What the search has taken in so far; the app shell keeps it current. */
function SearchIndex() {
  const s = useQuery(q.searchStatus()).data
  if (!s) return null
  return (
    <Group title="Search">
      <Count label="Files read" done={s.read + s.empty} of={s.read + s.empty + s.waiting} />
      {s.texts != null && s.embedded != null && <Count label="Texts indexed by meaning" done={s.embedded} of={s.texts} />}
      <div className="flex items-center gap-3 p-4">
        <span className="flex-1 font-medium">Last sync</span>
        <span className="text-sm text-muted-foreground">{s.syncing ? 'Running' : s.synced_at ? shortTime(new Date(s.synced_at * 1000).toISOString()) : 'Never'}</span>
      </div>
    </Group>
  )
}

function Count({ label, done, of }: { label: string; done: number; of: number }) {
  return (
    <div className="flex items-center gap-3 p-4">
      <span className="flex-1 font-medium">{label}</span>
      <span className="text-sm text-muted-foreground tabular-nums">{done === of ? done : `${done} of ${of}`}</span>
    </div>
  )
}

/** A titled card of rows. */
function Group({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="mb-6">
      <h2 className="mb-2 px-1 text-sm font-medium text-muted-foreground">{title}</h2>
      <div className="divide-y divide-border overflow-hidden rounded-xl bg-card">{children}</div>
    </section>
  )
}

/** The Microsoft account behind Teams, chats and mail; without it the website asks to connect first. */
function Microsoft() {
  const connected = useQuery({ ...q.me(), select: (m) => m.connections.microsoft.connected }).data
  const profile = useQuery({ ...q.msMe(), enabled: !!connected }).data
  const navigate = useNavigate()
  if (!connected || !profile) return null

  const disconnect = async () => {
    try {
      await api.disconnect('microsoft')
      queryClient.clear()
      void navigate({ to: '/connect' })
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  return (
    <div className="flex items-center gap-3 p-4">
      <span className="min-w-0 flex-1">
        <span className="block font-medium">Microsoft</span>
        <span className="block truncate text-sm text-muted-foreground">{profile.mail}</span>
      </span>
      <Button variant="secondary" size="sm" onClick={() => void disconnect()}>
        Disconnect
      </Button>
    </div>
  )
}

type Field = { key: string; label: string; type?: string }

const password: Field = { key: 'password', label: 'Password', type: 'password' }

/** The logins kept on the server; `cached` is what the website keeps of the service. */
const LOGINS: { service: Exclude<Service, 'microsoft'>; title: string; fields: Field[]; keepsPassword: boolean; cached: string }[] = [
  {
    service: 'untis',
    title: 'WebUntis',
    fields: [
      { key: 'server', label: 'Server (name.webuntis.com)' },
      { key: 'school', label: 'School (login name)' },
      { key: 'user', label: 'User' },
      password,
      { key: 'place', label: 'Place on the letter' },
    ],
    keepsPassword: true,
    cached: 'absences',
  },
  { service: 'moodle', title: 'Moodle', fields: [{ key: 'user', label: 'User' }, password], keepsPassword: true, cached: 'moodle' },
  {
    service: 'digi4school',
    title: 'digi4school',
    fields: [{ key: 'user', label: 'Email', type: 'email' }, password],
    keepsPassword: false,
    cached: 'books',
  },
]

/** A school service's login; the server checks it once at the service before storing it. */
function LoginCard({ service, title, fields, keepsPassword, cached }: (typeof LOGINS)[number]) {
  const qc = useQueryClient()
  const login = useQuery({ ...q.me(), select: (m) => m.connections[service] }).data
  const [form, setForm] = useState<Record<string, string> | null>(null)
  const [saving, setSaving] = useState(false)
  if (!login) return null
  const stored: Record<string, unknown> = login
  const blocked = 'blocked' in login && login.blocked

  // whatever the website kept was read with the old login
  const change = async (call: () => Promise<void>) => {
    setSaving(true)
    try {
      await call()
      setForm(null)
      if (service === 'moodle') forgetMoodle()
      qc.removeQueries({ queryKey: [cached] })
      await qc.invalidateQueries({ queryKey: ['me'] })
    } catch (e) {
      toast.error(errorText(e))
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="p-4">
      <div className="flex items-center gap-3">
        <span className="min-w-0 flex-1">
          <span className="block font-medium">{title}</span>
          {login.connected && (
            <span className={`block truncate text-sm ${blocked ? 'text-destructive' : 'text-muted-foreground'}`}>
              {blocked ? 'Signed out, log in again' : login.user}
            </span>
          )}
        </span>
        {!form && (
          <Button
            variant={login.connected && !blocked ? 'secondary' : 'default'}
            size="sm"
            onClick={() => setForm(Object.fromEntries(fields.map((f) => [f.key, f === password ? '' : String(stored[f.key] ?? '')])))}
          >
            {login.connected ? 'Edit' : 'Connect'}
          </Button>
        )}
      </div>
      {form && (
        <form
          className="mt-3 space-y-2"
          onSubmit={(e) => {
            e.preventDefault()
            void change(() => api.connect(service, form))
          }}
        >
          {service === 'untis' && <SchoolSearch pick={(server, school) => setForm({ ...form, server, school })} />}
          {fields.map((f) => (
            <Input
              key={f.key}
              type={f.type}
              aria-label={f.label}
              placeholder={f === password && login.connected && keepsPassword ? 'Password (unchanged)' : f.label}
              autoComplete={f === password ? 'new-password' : 'off'}
              value={form[f.key]}
              onChange={(e) => setForm({ ...form, [f.key]: e.target.value })}
            />
          ))}
          <div className="flex gap-2 pt-1">
            {login.connected && (
              <Button type="button" variant="ghost" size="sm" className="text-destructive" disabled={saving} onClick={() => void change(() => api.disconnect(service))}>
                Disconnect
              </Button>
            )}
            <Button type="button" variant="ghost" size="sm" className="ml-auto" onClick={() => setForm(null)}>
              Cancel
            </Button>
            <Button type="submit" size="sm" disabled={saving}>
              Save
            </Button>
          </div>
        </form>
      )}
    </div>
  )
}

/** Finds the school in WebUntis' public search and fills in its server and login name. */
function SchoolSearch({ pick }: { pick: (server: string, school: string) => void }) {
  const [term, setTerm] = useState('')
  const query = useDebounced(term.trim(), 400)
  const found = useQuery({
    queryKey: ['schools', query.toLowerCase()],
    queryFn: () => api.schools(query),
    enabled: query.length >= 3,
    staleTime: Infinity,
  })

  return (
    <div>
      <Input aria-label="Find your school" placeholder="Find your school (name or place)" value={term} onChange={(e) => setTerm(e.target.value)} />
      {query.length >= 3 && found.data && (
        <div className="mt-1 max-h-60 overflow-y-auto rounded-lg border">
          {found.data.tooMany && <p className="p-2 text-sm text-muted-foreground">Too many schools match, type more of the name.</p>}
          {!found.data.tooMany && !found.data.schools.length && <p className="p-2 text-sm text-muted-foreground">No school found.</p>}
          {found.data.schools.map((s) => (
            <button
              key={`${s.server}/${s.school}`}
              type="button"
              className="block w-full px-2 py-1.5 text-left hover:bg-muted"
              onClick={() => {
                pick(s.server, s.school)
                setTerm('')
              }}
            >
              <span className="block truncate text-sm">{s.name}</span>
              <span className="block truncate text-xs text-muted-foreground">{s.address}</span>
            </button>
          ))}
        </div>
      )}
      {found.error && <p className="mt-1 text-sm text-destructive">{errorText(found.error)}</p>}
    </div>
  )
}

/** Who is signed in to this website; with APP_AUTH=none there is nobody to show. */
function Account() {
  const account = useQuery({ ...q.me(), select: (m) => m.account }).data
  if (!account || (!account.name && !account.email)) return null

  const signOut = async () => {
    try {
      const { to } = await api.logout()
      queryClient.clear()
      forgetMoodle()
      window.location.assign(to)
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  return (
    <div className="flex items-center gap-3 p-4">
      <Avatar name={account.name || account.email} />
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{account.name || account.email}</span>
        {account.name && <span className="block truncate text-sm text-muted-foreground">{account.email}</span>}
      </span>
      <Button variant="secondary" size="sm" onClick={() => void signOut()}>
        Sign out
      </Button>
    </div>
  )
}

/** The browsers signed in to this website; each can be signed out from here. */
function Devices() {
  const qc = useQueryClient()
  const sessions = useQuery(q.sessions()).data
  if (!sessions?.length) return null

  const end = async (call: () => Promise<void>) => {
    try {
      await call()
      await qc.invalidateQueries({ queryKey: ['sessions'] })
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  return (
    <div className="p-4">
      <div className="flex items-center gap-3">
        <span className="flex-1 font-medium">Signed-in devices</span>
        {sessions.length > 1 && (
          <Button variant="secondary" size="sm" onClick={() => void end(api.endOtherSessions)}>
            Sign out the others
          </Button>
        )}
      </div>
      {sessions.map((s) => (
        <div key={s.id} className="mt-3 flex items-center gap-3">
          <span className="min-w-0 flex-1">
            <span className="block truncate">{s.device}</span>
            <span className="block text-sm text-muted-foreground">
              {s.current ? 'This device' : `Last used ${shortTime(new Date(s.usedAt * 1000).toISOString())}`}
            </span>
          </span>
          {!s.current && (
            <Button variant="secondary" size="sm" onClick={() => void end(() => api.endSession(s.id))}>
              Sign out
            </Button>
          )}
        </div>
      ))}
    </div>
  )
}

/** Deletes the account here after a second click; the school accounts stay. */
function DeleteAccount() {
  const signedIn = useQuery({ ...q.me(), select: (m) => !!(m.account.name || m.account.email) }).data
  const [asking, setAsking] = useState(false)
  if (!signedIn) return null

  const remove = async () => {
    try {
      await api.deleteAccount()
      queryClient.clear()
      forgetMoodle()
      window.location.assign('/')
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  return (
    <div className="p-4">
      <div className="flex items-center gap-3">
        <span className="flex-1 font-medium">Delete account</span>
        {!asking && (
          <Button variant="destructive" size="sm" onClick={() => setAsking(true)}>
            Delete
          </Button>
        )}
      </div>
      {asking && (
        <>
          <p className="mt-2 text-sm text-muted-foreground">
            Removes the stored logins, names and order, absences, books and connected apps from this website. Your school
            accounts stay as they are.
          </p>
          <div className="mt-3 flex gap-2">
            <Button variant="ghost" size="sm" className="ml-auto" onClick={() => setAsking(false)}>
              Cancel
            </Button>
            <Button variant="destructive" size="sm" onClick={() => void remove()}>
              Delete everything
            </Button>
          </div>
        </>
      )}
    </div>
  )
}

/** Scope names short enough for a chip; the full text shows on hover. */
const SCOPE_SHORT: Record<Scope, string> = {
  tasks: 'Assignments',
  courses: 'Courses',
  chats: 'Chat list',
  messages: 'Messages',
  files: 'Files',
  mail: 'Mail',
  people: 'People',
  absences: 'Absences',
  choices: 'Choices',
  books: 'Books',
  send: 'Send messages',
  mail_send: 'Send mail',
  edit: 'Edit messages',
  delete: 'Delete messages',
  upload: 'Upload files',
  remove_file: 'Remove files',
  toggle_turn_in: 'Turn in',
  excuse: 'Excuse letter',
  vote: 'Vote',
}

/** Apps that use the MCP for this user, each with its own scopes until it is disconnected. */
function ConnectedApps() {
  const qc = useQueryClient()
  const grants = useQuery(q.grants()).data
  const [open, setOpen] = useState<number | null>(null)
  if (!grants) return null
  const url = `${location.origin}/api/mcp`

  const change = async (call: () => Promise<void>) => {
    try {
      await call()
      await qc.invalidateQueries({ queryKey: ['grants'] })
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const toggle = (id: number, scopes: Scope[], scope: Scope) =>
    change(() => api.changeGrant(id, scopes.includes(scope) ? scopes.filter((s) => s !== scope) : [...scopes, scope]))

  return (
    <Group title="Connected apps">
      <div className="flex items-center gap-3 p-4">
        <span className="min-w-0 flex-1">
          <span className="block font-medium">MCP address</span>
          <span className="block truncate font-mono text-sm text-muted-foreground">{url}</span>
        </span>
        <Button variant="secondary" size="sm" onClick={() => void navigator.clipboard.writeText(url).then(() => toast.success('Copied'))}>
          Copy
        </Button>
      </div>
      {grants.map((g) => (
        <div key={g.id}>
          <button
            type="button"
            aria-expanded={open === g.id}
            onClick={() => setOpen(open === g.id ? null : g.id)}
            className="flex w-full items-center gap-3 p-4 text-left transition-colors hover:bg-white/5"
          >
            <span className="min-w-0 flex-1">
              <span className="block truncate font-medium">{g.name}</span>
              <span className="block truncate text-sm text-muted-foreground">{g.scopes.map((s) => SCOPE_SHORT[s]).join(', ')}</span>
            </span>
            <span className="shrink-0 text-xs text-muted-foreground">{shortTime(new Date(g.usedAt * 1000).toISOString())}</span>
            <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform', open === g.id && 'rotate-90')} />
          </button>
          {open === g.id && (
            <div className="space-y-3 px-4 pb-4">
              {[false, true].map((write) => (
                <div key={String(write)}>
                  <span className="mb-1.5 block text-xs text-muted-foreground">{write ? 'Change' : 'Read'}</span>
                  <div className="flex flex-wrap gap-1.5">
                    {SCOPES.filter((s) => WRITE_SCOPES.has(s) === write).map((s) => {
                      const on = g.scopes.includes(s)
                      return (
                        <button
                          key={s}
                          type="button"
                          title={SCOPE_TEXT[s]}
                          aria-pressed={on}
                          disabled={on && g.scopes.length === 1}
                          onClick={() => void toggle(g.id, g.scopes, s)}
                          className={cn(
                            'rounded-full px-2.5 py-0.5 text-xs font-medium transition-colors disabled:cursor-not-allowed',
                            on ? 'bg-primary text-primary-foreground' : 'bg-secondary text-muted-foreground hover:bg-accent',
                          )}
                        >
                          {SCOPE_SHORT[s]}
                        </button>
                      )
                    })}
                  </div>
                </div>
              ))}
              <Button variant="ghost" size="sm" className="-ml-3 text-destructive" onClick={() => void change(() => api.endGrant(g.id))}>
                Disconnect
              </Button>
            </div>
          )}
        </div>
      ))}
    </Group>
  )
}
