// The merged task list (docs/API.md, Tasks): ids carry their source.
import type { Task } from './types'

/** Not handed in yet and still open for it. */
export const isOpen = (t: Task) => t.state === 'open' && !(t.closes && Date.parse(t.closes) < Date.now())

/** `teams:{class}:{id}` -> the class and assignment ids. */
export function teamsIds(t: Pick<Task, 'id'>) {
  const [, classId, id] = t.id.split(':')
  return { classId, id }
}

/** `moodle:{course}:{cmid}` -> the course id and the cmid. */
export function moodleIds(t: Pick<Task, 'id'>) {
  const [, courseId, cmid] = t.id.split(':')
  return { courseId, cmid: Number(cmid) }
}

const STALE = 60 * 86_400_000

/** Still worth doing: open, and not abandoned long ago. */
export const worthDoing = (t: Task) => isOpen(t) && (!t.due || Date.parse(t.due) > Date.now() - STALE)
