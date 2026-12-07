// Filters typed into a search field, as in Discord (AI-written): typing offers `subject:`, `kind:`, `from:`, `after:`
// and `before:` at every new word, then their values, and Ctrl+Space asks for them; picked filters stay words of the
// query and show as chips that take them out.
import { useState, type KeyboardEvent, type ReactNode } from 'react'
import { X } from 'lucide-react'
import { hueOf, tint, useSubjectIndex } from '@/lib/subjects'
import { useTeachers } from '@/lib/teachers'
import { isoDay } from '@/lib/timetable'
import { cn } from '@/lib/utils'

type Key = 'subject' | 'kind' | 'from' | 'after' | 'before'

const KEYS: { key: Key; hint: string }[] = [
  { key: 'subject', hint: 'a subject' },
  { key: 'kind', hint: 'files, assignments or book pages' },
  { key: 'from', hint: 'who put it up' },
  { key: 'after', hint: 'a day' },
  { key: 'before', hint: 'a day' },
]

const KINDS = [
  { value: 'file', label: 'Files' },
  { value: 'task', label: 'Assignments' },
  { value: 'book', label: 'Book pages' },
]

const NAMES: Record<Key, string> = { subject: 'Subject', kind: 'Kind', from: 'From', after: 'After', before: 'Before' }

type Option = { word: string; label: ReactNode; hint?: string; hue?: number }

const daysAgo = (n: number) => {
  const d = new Date()
  d.setDate(d.getDate() - n)
  return isoDay(d)
}

/** The word being typed: the last one, unless a space ends the text. */
const lastWord = (text: string) => (/\s$/.test(text) ? '' : (text.split(/\s+/).at(-1) ?? ''))

const filterOf = (w: string) => {
  const [key, value] = w.split(/:(.*)/s)
  return KEYS.some((k) => k.key === key) && value ? { key: key as Key, value } : undefined
}

/**
 * Suggestions under a search field and chips for its filters. Hand `field` to the field, render `menu` in a relative
 * box around it and `chips` where they fit.
 */
export function useSearchFilters(text: string, setText: (t: string) => void, { subjects: withSubjects = true } = {}) {
  const [focused, setFocused] = useState(false)
  const [at, setAt] = useState<number | null>(null)
  const [closed, setClosed] = useState<string | null>(null)
  const [asked, setAsked] = useState<string | null>(null)
  const subjects = useSubjectIndex()
  const teachers = useTeachers()
  const keys = KEYS.filter((k) => withSubjects || k.key !== 'subject')

  const word = lastWord(text)
  const [typedKey, typedValue] = word.includes(':') ? word.split(/:(.*)/s) : [undefined, word]
  const lower = typedValue.toLowerCase()

  const words = text.split(/\s+/).filter(Boolean)
  // a key takes one value, so used keys go
  const unused = keys.filter((k) => !words.some((w) => filterOf(w)?.key === k.key))
  // Ctrl+Space asked for the filters while a plain word was typed: they come after it
  const append = asked === text && typedKey === undefined && !!word && !unused.some((k) => k.key.startsWith(lower))
  // offered at a fresh word without being asked: Enter still opens the results until an arrow picks one
  const idle = typedKey === undefined && !word && asked !== text

  let options: Option[] = []
  if (typedKey === undefined) {
    options = unused
      .filter((k) => append || k.key.startsWith(lower))
      .map((k) => ({ word: `${k.key}:`, label: `${k.key}:`, hint: k.hint }))
  } else if (typedKey === 'subject' && withSubjects) {
    options = subjects.list
      .map((s) => ({ s, value: s.untis[0] ?? s.name }))
      .filter(({ s, value }) => !/\s/.test(value) && [s.name, ...s.untis].some((n) => n.toLowerCase().startsWith(lower)))
      .map(({ s, value }) => ({ word: `subject:${value}`, label: s.name, hint: value !== s.name ? value : undefined, hue: hueOf(s) }))
  } else if (typedKey === 'kind') {
    options = KINDS.filter((k) => k.value.startsWith(lower) || k.label.toLowerCase().startsWith(lower)).map((k) => ({
      word: `kind:${k.value}`,
      label: k.label,
    }))
  } else if (typedKey === 'from') {
    const seen = new Set<string>()
    options = teachers.codes
      .map((code) => teachers.get(code)?.name)
      .filter((name): name is string => !!name && name.toLowerCase().includes(lower))
      .flatMap((name) => {
        const surname = name.split(/\s+/).at(-1)!
        if (seen.has(surname)) return []
        seen.add(surname)
        const s = teachers.subject(teachers.codes.find((c) => teachers.get(c)?.name === name)!)
        return [{ word: `from:${surname}`, label: name, hue: s && hueOf(s) }]
      })
  } else if (typedKey === 'after' || typedKey === 'before') {
    options = [
      { word: daysAgo(0), label: 'Today' },
      { word: daysAgo(1), label: 'Yesterday' },
      { word: daysAgo(7), label: 'A week ago' },
      { word: daysAgo(30), label: 'A month ago' },
    ]
      .filter((o) => !lower || o.word.startsWith(lower) || o.label.toLowerCase().startsWith(lower))
      .map((o) => ({ word: `${typedKey}:${o.word}`, label: o.label, hint: o.word }))
  }
  options = options.slice(0, 8)

  const open = focused && options.length > 0 && closed !== text
  const pickAt = Math.min(at ?? (idle ? -1 : 0), options.length - 1)

  const pick = (o: Option) => {
    const rest = append ? `${text} ` : word ? text.slice(0, text.length - word.length) : text
    setText(rest + o.word + (o.word.endsWith(':') ? '' : ' '))
    setAt(null)
  }

  /** Arrows, Enter and Tab work the menu while it is open, Ctrl+Space opens it; true when the key was taken. */
  const onKey = (e: KeyboardEvent) => {
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
    if (e.key === ' ' && e.ctrlKey) {
      setClosed(null)
      setAsked(text)
    } else if (!open) return false
    else if (step) setAt(pickAt < 0 ? (step > 0 ? 0 : options.length - 1) : (pickAt + step + options.length) % options.length)
    else if (e.key === 'Enter' && pickAt >= 0) pick(options[pickAt])
    else if (e.key === 'Tab') pick(options[Math.max(pickAt, 0)])
    else if (e.key === 'Escape') setClosed(text)
    else return false
    e.preventDefault()
    return true
  }

  const filters = words.map(filterOf).filter((f) => !!f && (f.key !== 'subject' || withSubjects))
  const remove = (i: number) => {
    const shown = words.filter((w) => filterOf(w) && (filterOf(w)!.key !== 'subject' || withSubjects))
    setText(words.filter((w) => w !== shown[i]).join(' ') + ' ')
  }
  const valueLabel = (key: Key, value: string) => {
    if (key === 'subject') return subjects.list.find((s) => [s.name, ...s.untis].some((n) => n.toLowerCase() === value.toLowerCase()))?.name ?? value
    if (key === 'kind') return KINDS.find((k) => k.value === value.toLowerCase())?.label ?? value
    return value
  }

  const menu = open && (
    <ul role="listbox" className="absolute inset-x-0 top-full z-30 mt-1 overflow-hidden rounded-lg border bg-popover p-1 text-sm shadow-lg">
      {typedKey === undefined && <li className="px-2.5 pt-1 pb-1.5 text-xs font-medium text-muted-foreground">Filters</li>}
      {options.map((o, i) => (
        <li
          key={o.word}
          role="option"
          aria-selected={i === pickAt}
          onMouseDown={(e) => {
            e.preventDefault()
            pick(o)
          }}
          onMouseEnter={() => setAt(i)}
          className={cn('flex cursor-pointer items-baseline gap-2 rounded-md px-2.5 py-1.5', i === pickAt && 'bg-accent')}
        >
          <span className={cn('font-medium', o.hue !== undefined && 'text-(--subject-line)')} style={o.hue !== undefined ? tint(o.hue) : undefined}>
            {o.label}
          </span>
          {o.hint && <span className="truncate text-muted-foreground">{o.hint}</span>}
        </li>
      ))}
    </ul>
  )

  const chips = filters.length > 0 && (
    <div className="flex flex-wrap gap-1.5">
      {filters.map((f, i) => (
        <span key={i} className="flex items-center gap-1 rounded-full bg-secondary py-0.5 pr-1 pl-2.5 text-xs">
          <span className="text-muted-foreground">{NAMES[f!.key]}</span>
          <span className="font-medium">{valueLabel(f!.key, f!.value)}</span>
          <button
            type="button"
            onClick={() => remove(i)}
            className="grid size-4 place-items-center rounded-full text-muted-foreground hover:bg-background hover:text-foreground"
            aria-label={`Remove ${NAMES[f!.key].toLowerCase()} filter`}
          >
            <X className="size-3" />
          </button>
        </span>
      ))}
    </div>
  )

  const field = {
    onFocus: () => setFocused(true),
    onBlur: () => setFocused(false),
  }

  return { menu, chips, onKey, field }
}
