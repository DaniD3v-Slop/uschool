import { useNavigate, useSearch } from '@tanstack/react-router'
import { Empty } from '@/components/Empty'
import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { ErrorView, FailedServices } from '@/components/ErrorView'
import { SearchField } from '@/components/SearchField'
import { TaskList } from '@/components/TaskList'
import { worthDoing } from '@/lib/tasks'
import { useSubjectIndex } from '@/lib/subjects'
import { Skeleton } from '@/components/ui/skeleton'
import { fold } from '@/lib/books'
import { q } from '@/lib/query'
import { tabClass } from '@/lib/utils'

export function AssignmentsPage() {
  const { all } = useSearch({ from: '/shell/assignments' })
  const navigate = useNavigate()
  const list = useQuery(q.tasks())
  const index = useSubjectIndex()
  const [term, setTerm] = useState('')
  const t = fold(term.trim())
  const shown = (list.data?.items ?? []).filter(
    (x) => (all || worthDoing(x)) && (!t || fold(`${x.title} ${x.course.name} ${index.course(x.course.id)?.name ?? ''}`).includes(t)),
  )
  const ordered = all ? [...shown].sort((a, b) => (b.due ?? '').localeCompare(a.due ?? '')) : shown

  return (
    <div className="tm-scroll mx-auto h-full max-w-2xl overflow-y-auto p-3 md:p-6">
      <div className="mb-3 flex items-center gap-2 px-2">
        <h1 className="flex-1 text-xl font-semibold">Assignments</h1>
        {(['Open', 'All'] as const).map((label) => {
          const active = (label === 'All') === !!all
          return (
            <button
              key={label}
              onClick={() => void navigate({ to: '/assignments', search: label === 'All' ? { all: true } : {}, replace: true })}
              className={tabClass(active)}
            >
              {label}
            </button>
          )
        })}
      </div>
      <SearchField className="mb-3" placeholder="Search assignments, courses, subjects" shortcut="Search assignments" value={term} onChange={setTerm} />
      {list.isError && <ErrorView error={list.error} retry={() => void list.refetch()} />}
      <FailedServices failed={list.data?.failed} />
      {list.isPending && Array.from({ length: 6 }, (_, i) => <Skeleton key={i} className="mb-2 h-16 rounded-lg" />)}
      {list.data && ordered.every((x) => x.hidden) && <Empty>{t ? 'Nothing found' : 'Nothing open'}</Empty>}
      <TaskList items={ordered} />
    </div>
  )
}
