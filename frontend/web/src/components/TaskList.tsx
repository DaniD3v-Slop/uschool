// The one list of tasks (AI-written): each row opens the task, right click renames or hides it.
import { CheckCircle2 } from 'lucide-react'
import { PrefList, Row } from '@/components/PrefList'
import { dueText } from '@/lib/format'
import { subjectTint, useSubjectIndex } from '@/lib/subjects'
import { moodleIds, teamsIds } from '@/lib/tasks'
import type { Task } from '@/lib/types'
import { cn } from '@/lib/utils'

/** The due date, or a tick once handed in. */
function DueMark({ t }: { t: Task }) {
  if (t.state !== 'open') return <CheckCircle2 className="size-5 shrink-0 text-primary" />
  const due = dueText(t.due)
  return (
    <span className={cn('shrink-0 text-right text-xs', due.late ? 'text-destructive' : due.soon ? 'text-amber-400' : 'text-muted-foreground')}>
      {due.text}
    </span>
  )
}

/** Each task opens in its own service's page; the menu's props go to the row. */
function TaskRow({ t, ...menu }: { t: Task & { name: string } } & React.HTMLAttributes<HTMLElement>) {
  const mark = subjectTint(useSubjectIndex().course(t.course.id))
  const props = { ...menu, ...mark, className: cn('px-3', mark.className), lead: null, name: t.name, sub: t.course.name, end: <DueMark t={t} /> }
  if (t.source === 'moodle') {
    const { courseId, cmid } = moodleIds(t)
    return <Row {...props} link={{ to: '/moodle/$courseId', params: { courseId }, search: { a: cmid } }} />
  }
  return <Row {...props} link={{ to: '/assignments/$classId/$id', params: teamsIds(t) }} />
}

/** Tasks in the given order, hidden ones folded away. */
export function TaskList({ items }: { items: Task[] }) {
  return <PrefList kind="task" items={items.map((t) => ({ ...t, name: t.title }))} lead={() => null} row={(t) => <TaskRow t={t} />} />
}
