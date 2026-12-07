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
import { hueOf, hueTrack, subjectsQ, tint, type Subject, type SubjectInput } from '@/lib/subjects'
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

/** `id` is the saved subject's, whose automatic hue comes from it. */
export function Editor({
  id,
  value,
  parts,
  owner,
  onSave,
  onDelete,
  onCancel,
}: {
  id?: number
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
  const hue = hueOf({ ...v, id })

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
      <div className="flex items-center gap-3">
        <input
          type="range"
          min={0}
          max={359}
          value={hue}
          aria-label="Color"
          aria-valuetext={v.hue == null ? `Hue ${hue}, automatic` : `Hue ${hue}`}
          onChange={(e) => setV({ ...v, hue: Number(e.target.value) })}
          onKeyDown={(e) => {
            if (e.key !== 'PageUp' && e.key !== 'PageDown') return
            e.preventDefault()
            setV({ ...v, hue: Math.min(359, Math.max(0, hue + (e.key === 'PageUp' ? 15 : -15))) })
          }}
          style={{ background: hueTrack }}
          className="h-2 min-w-0 flex-1 cursor-pointer appearance-none rounded-full outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-card [&::-moz-range-thumb]:size-4 [&::-moz-range-thumb]:rounded-full [&::-moz-range-thumb]:border-2 [&::-moz-range-thumb]:border-foreground [&::-moz-range-thumb]:bg-(--subject-line) [&::-webkit-slider-thumb]:size-4 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:border-2 [&::-webkit-slider-thumb]:border-foreground [&::-webkit-slider-thumb]:bg-(--subject-line)"
        />
        <button
          type="button"
          tabIndex={v.hue == null ? -1 : 0}
          aria-pressed={v.hue == null}
          onClick={() => setV({ ...v, hue: null })}
          className={cn('shrink-0 text-xs', v.hue == null ? 'text-foreground' : 'text-muted-foreground hover:text-foreground')}
        >
          Automatic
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
