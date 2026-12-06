import { useMemo, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Search, Sparkles } from 'lucide-react'
import { toast } from 'sonner'
import { ErrorView } from '@/components/ErrorView'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { errorText } from '@/lib/api'
import { booksQ, fold } from '@/lib/books'
import { courseTitle } from '@/lib/moodle'
import { q } from '@/lib/query'
import { HUES, hueOf, subjectsApi, subjectsQ, suggest, tint, type Subject, type SubjectInput } from '@/lib/subjects'
import { cn } from '@/lib/utils'

/** Something a subject can hold: a WebUntis code, a course or a book, under one key as the server stores it. */
type Part = { key: string; kind: 'untis' | 'courses' | 'books'; label: string; detail: string }

const KINDS = [
  ['untis', 'WebUntis'],
  ['courses', 'Courses'],
  ['books', 'Books'],
] as const

/** Every code, course and book there is, for picking and for showing a subject's parts by name. */
function useParts() {
  const subjects = useQuery(subjectsQ.list())
  const courses = useQuery(q.courses())
  const books = useQuery(booksQ.shelf())
  return useMemo(() => {
    const parts: Part[] = [
      ...(subjects.data?.untis ?? []).map((c) => ({ key: c.code, kind: 'untis' as const, label: c.code, detail: c.name === c.code ? '' : c.name })),
      ...(courses.data?.items ?? []).map((c) => ({
        key: c.id,
        kind: 'courses' as const,
        label: c.source === 'moodle' ? courseTitle(c).title : c.name,
        detail: c.source === 'moodle' ? 'Moodle' : 'Teams',
      })),
      ...(books.data?.books ?? []).map((b) => ({ key: String(b.id), kind: 'books' as const, label: b.name, detail: b.publisher })),
    ]
    return { parts, courses: courses.data?.items ?? [], books: books.data?.books ?? [] }
  }, [subjects.data, courses.data, books.data])
}

const input = (s: Subject): SubjectInput => ({ name: s.name, hue: s.hue, untis: s.untis, courses: s.courses, books: s.books })

/** The user's subjects: each puts WebUntis codes, courses and books under one name and color. */
export function SubjectsPage() {
  const subjects = useQuery(subjectsQ.list())
  const { parts, courses, books } = useParts()
  const qc = useQueryClient()
  const [term, setTerm] = useState('')
  const [open, setOpen] = useState<number | 'new' | null>(null)
  const t = fold(term.trim())
  const list = subjects.data?.subjects ?? []

  const byKey = useMemo(() => new Map(parts.map((p) => [`${p.kind}:${p.key}`, p])), [parts])
  const partsOf = (s: SubjectInput) => KINDS.flatMap(([kind]) => s[kind].map((k) => byKey.get(`${kind}:${k}`) ?? { key: k, kind, label: k, detail: '' }))

  const found = list.filter((s) => !t || fold(s.name).includes(t) || partsOf(s).some((p) => fold(`${p.label} ${p.detail}`).includes(t)))

  const taken = useMemo(() => new Set(list.flatMap((s) => [...s.untis.map((c) => `untis:${c}`), ...s.courses, ...s.books.map((b) => `book:${b}`)])), [list])
  const proposals = useMemo(
    () => suggest(subjects.data?.untis ?? [], taken, courses, books.map((b) => ({ id: b.id, name: b.name }))),
    [subjects.data, taken, courses, books],
  )

  const run = async (action: () => Promise<unknown>) => {
    try {
      await action()
      setOpen(null)
      await qc.invalidateQueries({ queryKey: ['subjects'] })
      await qc.invalidateQueries({ queryKey: ['absences', 'attendance'] })
    } catch (e) {
      toast.error(errorText(e))
    }
  }
  const addAll = () => run(async () => {
    for (const p of proposals) await subjectsApi.create(p)
  })

  return (
    <div className="tm-scroll mx-auto h-full max-w-3xl overflow-y-auto px-4 pb-10">
      <div className="flex h-14 items-center gap-2">
        <h1 className="flex-1 text-xl font-semibold">Subjects</h1>
        {proposals.length > 0 && (
          <Button variant="ghost" size="sm" onClick={() => void addAll()} title="One subject per WebUntis subject, with the courses and books whose names fit">
            <Sparkles /> Add {proposals.length} from WebUntis
          </Button>
        )}
        <Button size="sm" onClick={() => setOpen('new')}>
          <Plus /> New
        </Button>
      </div>
      <div className="relative mb-3">
        <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input className="pl-8" placeholder="Search subjects, codes, courses, books" aria-label="Search" value={term} onChange={(e) => setTerm(e.target.value)} />
      </div>

      {subjects.isError && <ErrorView error={subjects.error} retry={() => void subjects.refetch()} />}
      {subjects.isPending && Array.from({ length: 5 }, (_, i) => <Skeleton key={i} className="mb-2 h-14 rounded-lg" />)}

      {open === 'new' && (
        <Editor
          value={{ name: '', hue: null, untis: [], courses: [], books: [] }}
          parts={parts}
          owner={(p) => list.find((s) => s[p.kind].includes(p.key))}
          onSave={(v) => run(() => subjectsApi.create(v))}
          onCancel={() => setOpen(null)}
        />
      )}

      <ul className="space-y-1.5">
        {found.map((s) =>
          open === s.id ? (
            <li key={s.id}>
              <Editor
                value={input(s)}
                parts={parts}
                owner={(p) => list.find((o) => o.id !== s.id && o[p.kind].includes(p.key))}
                onSave={(v) => run(() => subjectsApi.update(s.id, v))}
                onDelete={() => run(() => subjectsApi.remove(s.id))}
                onCancel={() => setOpen(null)}
              />
            </li>
          ) : (
            <li key={s.id}>
              <button
                onClick={() => setOpen(s.id)}
                style={tint(hueOf(s))}
                className="flex w-full items-center gap-3 rounded-lg border-l-4 border-(--subject-line) bg-(--subject-bg) px-3 py-2.5 text-left"
              >
                <span className="w-40 shrink-0 truncate font-medium text-(--subject-text)">{s.name}</span>
                <span className="min-w-0 flex-1 truncate text-sm text-muted-foreground">
                  {partsOf(s)
                    .map((p) => p.label)
                    .join(' · ') || 'Nothing linked'}
                </span>
              </button>
            </li>
          ),
        )}
      </ul>

      {subjects.data && !list.length && open !== 'new' && (
        <p className="p-10 text-center text-muted-foreground">
          {proposals.length ? 'Add your subjects from WebUntis, or make one yourself' : 'Make a subject to give its lessons, courses and books one name and color'}
        </p>
      )}
      {t && list.length > 0 && !found.length && <p className="p-10 text-center text-muted-foreground">Nothing found</p>}
    </div>
  )
}

function Editor({
  value,
  parts,
  owner,
  onSave,
  onDelete,
  onCancel,
}: {
  value: SubjectInput
  parts: Part[]
  owner: (p: Part) => Subject | undefined
  onSave: (v: SubjectInput) => Promise<void>
  onDelete?: () => Promise<void>
  onCancel: () => void
}) {
  const [v, setV] = useState(value)
  const [term, setTerm] = useState('')
  const t = fold(term.trim())
  const hue = hueOf(v)

  const has = (p: Part) => v[p.kind].includes(p.key)
  const flip = (p: Part) => setV({ ...v, [p.kind]: has(p) ? v[p.kind].filter((k) => k !== p.key) : [...v[p.kind], p.key] })
  // picked parts stay on top; the rest only shows when searched for, so the list stays short
  const shown = (kind: Part['kind']) =>
    parts.filter((p) => p.kind === kind && (has(p) || (t && fold(`${p.label} ${p.detail}`).includes(t)))).sort((a, b) => Number(has(b)) - Number(has(a)))

  return (
    <form
      style={tint(hue)}
      className="mb-3 space-y-4 rounded-lg border border-(--subject-line) bg-card p-4"
      onSubmit={(e) => {
        e.preventDefault()
        void onSave(v)
      }}
    >
      <Input autoFocus value={v.name} onChange={(e) => setV({ ...v, name: e.target.value })} maxLength={80} placeholder="Name" aria-label="Name" />
      <div className="flex flex-wrap items-center gap-1.5" role="radiogroup" aria-label="Color">
        {HUES.map((h) => (
          <button
            key={h}
            type="button"
            role="radio"
            aria-checked={v.hue === h}
            aria-label={`Hue ${h}`}
            onClick={() => setV({ ...v, hue: h })}
            style={tint(h)}
            className={cn('size-6 rounded-sm bg-(--subject-line)', v.hue === h && 'ring-2 ring-foreground ring-offset-2 ring-offset-card')}
          />
        ))}
        <button type="button" onClick={() => setV({ ...v, hue: null })} className={cn('ml-1 text-xs text-muted-foreground', v.hue == null && 'text-foreground')}>
          From the name
        </button>
      </div>
      <div className="relative">
        <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input className="pl-8" placeholder="Find codes, courses and books to add" aria-label="Find parts" value={term} onChange={(e) => setTerm(e.target.value)} />
      </div>
      {KINDS.map(([kind, title]) => {
        const items = shown(kind)
        if (!items.length) return null
        return (
          <section key={kind}>
            <h3 className="mb-1.5 text-xs font-medium text-muted-foreground uppercase">{title}</h3>
            <div className="flex flex-wrap gap-1.5">
              {items.slice(0, 40).map((p) => {
                const other = owner(p)
                return (
                  <button
                    key={p.key}
                    type="button"
                    aria-pressed={has(p)}
                    onClick={() => flip(p)}
                    title={other && !has(p) ? `In ${other.name}; adding moves it here` : p.detail}
                    className={cn(
                      'max-w-full truncate rounded-md border px-2 py-1 text-sm',
                      has(p) ? 'border-(--subject-line) bg-(--subject-bg) text-(--subject-text)' : 'text-muted-foreground hover:text-foreground',
                    )}
                  >
                    {p.label}
                    {p.detail && <span className="ml-1.5 text-xs opacity-60">{p.detail}</span>}
                    {other && !has(p) && <span className="ml-1.5 text-xs opacity-60">in {other.name}</span>}
                  </button>
                )
              })}
            </div>
          </section>
        )
      })}
      <div className="flex gap-2">
        <Button type="submit" disabled={!v.name.trim()}>
          Save
        </Button>
        <Button type="button" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <div className="flex-1" />
        {onDelete && (
          <Button type="button" variant="ghost" className="text-destructive" onClick={() => void onDelete()}>
            Delete
          </Button>
        )}
      </div>
    </form>
  )
}
