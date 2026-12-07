// The subjects a teacher teaches the user, as marks in their colors (AI-written).
import { hueOf, tint, type Subject } from '@/lib/subjects'

export function Taught({ subjects }: { subjects: Subject[] }) {
  return subjects.map((s) => (
    <span key={s.id} className="shrink-0 text-xs font-medium text-(--subject-line)" style={tint(hueOf(s))}>
      {s.name}
    </span>
  ))
}
