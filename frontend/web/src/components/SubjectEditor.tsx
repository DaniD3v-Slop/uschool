// Making and changing a subject (AI-written): its name, color, and which WebUntis codes, courses and books it holds.
import { useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Section } from '@/components/Section'
import { SearchField } from '@/components/SearchField'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { booksQ, fold } from '@/lib/books'
import { courseTitle } from '@/lib/moodle'
import { q } from '@/lib/query'
import { HUES, hueOf, subjectsQ, tint, type Subject, type SubjectInput } from '@/lib/subjects'
import { cn } from '@/lib/utils'

/** Something a subject can hold: a WebUntis code, a course or a book, under one key as the server stores it. */
export type Part = { key: string; kind: 'untis' | 'courses' | 'books'; label: string; detail: string }

export const KINDS = [
  ['untis', 'WebUntis'],
  ['courses', 'Courses'],
  ['books', 'Books'],
] as const

/** Every code, course and book there is, for picking and for showing a subject's parts by name. */
export function useParts() {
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

export function Editor({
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
  const [sure, setSure] = useState(false)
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
      <SearchField placeholder="Find codes, courses and books to add" value={term} onChange={setTerm} />
      {KINDS.map(([kind, title]) => {
        const items = shown(kind)
        if (!items.length) return null
        return (
          <Section key={kind} title={title}>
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
                    {p.detail && p.kind !== 'untis' && <span className="ml-1.5 text-xs opacity-60">{p.detail}</span>}
                    {other && !has(p) && <span className="ml-1.5 text-xs opacity-60">in {other.name}</span>}
                  </button>
                )
              })}
            </div>
          </Section>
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
          <label className="flex items-center gap-2 px-2 text-sm text-muted-foreground">
            <input type="checkbox" className="accent-primary" checked={v.hidden} onChange={(e) => setV({ ...v, hidden: e.target.checked })} /> Hidden
          </label>
        )}
        {onDelete && (
          <Button type="button" variant="ghost" className="text-destructive" onClick={() => (sure ? void onDelete() : setSure(true))}>
            {sure ? 'Delete for good' : 'Delete'}
          </Button>
        )}
      </div>
    </form>
  )
}
