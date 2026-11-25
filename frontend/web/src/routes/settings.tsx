import { useState } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'
import { Avatar } from '@/components/Avatar'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { ScopePicker } from '@/components/ScopePicker'
import { api, errorText, SCOPE_TEXT, SCOPES, type Scope, type Service } from '@/lib/api'
import { shortTime } from '@/lib/format'
import { forgetMoodle } from '@/lib/moodle'
import { q, queryClient } from '@/lib/query'
import { useDebounced } from '@/lib/utils'

export function SettingsPage() {
  const connected = useQuery({ ...q.me(), select: (m) => m.connections.microsoft.connected }).data
  const profile = useQuery({ ...q.msMe(), enabled: !!connected }).data
  const navigate = useNavigate()
  const [perm, setPerm] = useState(typeof Notification === 'undefined' ? 'denied' : Notification.permission)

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
    <div className="mx-auto max-w-xl p-3 md:p-6">
      <h1 className="mb-4 px-1 text-xl font-semibold">Settings</h1>
      <Account />
      {connected && profile && (
        <section className="mt-3 flex items-center gap-3 rounded-xl bg-card p-4">
          <Avatar name={profile.name} />
          <span className="min-w-0 flex-1">
            <span className="block truncate font-medium">{profile.name}</span>
            <span className="block truncate text-sm text-muted-foreground">{profile.mail}</span>
          </span>
          <Button variant="secondary" size="sm" onClick={disconnect}>
            Disconnect
          </Button>
        </section>
      )}
      <section className="mt-3 flex items-center gap-3 rounded-xl bg-card p-4">
        <span className="flex-1 font-medium">Notifications</span>
        {perm === 'granted' ? (
          <span className="text-sm text-muted-foreground">On</span>
        ) : (
          <Button
            size="sm"
            disabled={perm === 'denied'}
            onClick={() => void Notification.requestPermission().then(setPerm)}
          >
            {perm === 'denied' ? 'Blocked' : 'Turn on'}
          </Button>
        )}
      </section>
      <ConnectedApps />
      {LOGINS.map((l) => (
        <LoginCard key={l.service} {...l} />
      ))}
      <Devices />
      <DeleteAccount />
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
    <section className="mt-3 rounded-xl bg-card p-4">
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
    </section>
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
    <section className="flex items-center gap-3 rounded-xl bg-card p-4">
      <Avatar name={account.name || account.email} />
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{account.name || account.email}</span>
        {account.name && <span className="block truncate text-sm text-muted-foreground">{account.email}</span>}
      </span>
      <Button variant="secondary" size="sm" onClick={() => void signOut()}>
        Sign out
      </Button>
    </section>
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
    <section className="mt-3 rounded-xl bg-card p-4">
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
    </section>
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
    <section className="mt-3 rounded-xl bg-card p-4">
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
    </section>
  )
}

/** Apps that use the MCP for this user, each until it is disconnected. */
function ConnectedApps() {
  const qc = useQueryClient()
  const grants = useQuery(q.grants()).data
  // The grant whose access is being edited, with the scopes picked so far.
  const [editing, setEditing] = useState<{ id: number; picked: Set<Scope> } | null>(null)
  if (!grants) return null

  const end = async (id: number) => {
    try {
      await api.endGrant(id)
      await qc.invalidateQueries({ queryKey: ['grants'] })
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  const save = async () => {
    if (!editing) return
    try {
      await api.changeGrant(editing.id, [...editing.picked])
      await qc.invalidateQueries({ queryKey: ['grants'] })
      setEditing(null)
    } catch (e) {
      toast.error(errorText(e))
    }
  }

  return (
    <section className="mt-3 rounded-xl bg-card p-4">
      <span className="block font-medium">Connected apps</span>
      {grants.length === 0 && (
        <span className="block text-sm text-muted-foreground">
          None. MCP clients connect to <span className="font-mono">{location.origin}/api/mcp</span>
        </span>
      )}
      {grants.map((g) => (
        <div key={g.id} className="mt-3">
          <div className="flex items-center gap-3">
            <span className="min-w-0 flex-1">
              <span className="block truncate">{g.name}</span>
              <span className="block text-sm text-muted-foreground">
                Last used {shortTime(new Date(g.usedAt * 1000).toISOString())} · {g.scopes.map((s) => SCOPE_TEXT[s]).join(', ')}
              </span>
            </span>
            <Button variant="secondary" size="sm" onClick={() => setEditing(editing?.id === g.id ? null : { id: g.id, picked: new Set(g.scopes) })}>
              Access
            </Button>
            <Button variant="secondary" size="sm" onClick={() => void end(g.id)}>
              Disconnect
            </Button>
          </div>
          {editing?.id === g.id && (
            <div className="mt-3 flex flex-col gap-4 rounded-lg border border-border p-3">
              <ScopePicker scopes={SCOPES} picked={editing.picked} onChange={(picked) => setEditing({ id: g.id, picked })} />
              <div className="flex gap-2">
                <Button size="sm" disabled={editing.picked.size === 0} onClick={() => void save()}>
                  Save
                </Button>
                <Button variant="ghost" size="sm" onClick={() => setEditing(null)}>
                  Cancel
                </Button>
              </div>
            </div>
          )}
        </div>
      ))}
    </section>
  )
}
