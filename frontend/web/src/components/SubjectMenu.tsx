// The Subject entry of a course's right-click menu (AI-written): puts the course into one subject or none.
import { useQueryClient } from '@tanstack/react-query'
import { Check, GraduationCap } from 'lucide-react'
import { toast } from 'sonner'
import { ContextMenuItem, ContextMenuSeparator, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger } from '@/components/ui/context-menu'
import { errorText } from '@/lib/api'
import { hueOf, subjectsApi, tint, useSubjectIndex, type Subject } from '@/lib/subjects'

const without = (s: Subject, course: string) => ({ ...s, courses: s.courses.filter((c) => c !== course) })

export function SubjectMenu({ course }: { course: string }) {
  const index = useSubjectIndex()
  const qc = useQueryClient()
  const owner = index.course(course)

  const move = async (to?: Subject) => {
    try {
      if (owner) await subjectsApi.update(owner.id, without(owner, course))
      if (to) await subjectsApi.update(to.id, { ...without(to, course), courses: [...to.courses, course] })
    } catch (e) {
      toast.error(errorText(e))
    }
    await qc.invalidateQueries({ queryKey: ['subjects'] })
  }

  return (
    <>
      <ContextMenuSeparator />
      <ContextMenuSub>
        <ContextMenuSubTrigger>
          <GraduationCap /> Subject
        </ContextMenuSubTrigger>
        <ContextMenuSubContent>
          {index.list.map((s) => (
            <ContextMenuItem key={s.id} onSelect={() => s !== owner && void move(s)} style={tint(hueOf(s))}>
              <span className="size-2.5 shrink-0 rounded-full bg-(--subject-line)" />
              <span className="flex-1 truncate">{s.name}</span>
              {s === owner && <Check />}
            </ContextMenuItem>
          ))}
          {owner && (
            <>
              <ContextMenuSeparator />
              <ContextMenuItem onSelect={() => void move()}>No subject</ContextMenuItem>
            </>
          )}
          {!index.list.length && <p className="px-2.5 py-1.5 text-sm text-muted-foreground">No subjects yet</p>}
        </ContextMenuSubContent>
      </ContextMenuSub>
    </>
  )
}
