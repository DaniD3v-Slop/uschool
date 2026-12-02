import { Link } from '@tanstack/react-router'
import { Search } from 'lucide-react'

/** Opens the search over one course: `moodle:{id}` or `teams:{team}`. */
export function CourseSearch({ course }: { course: string }) {
  return (
    <Link
      to="/search"
      search={{ course }}
      className="shrink-0 rounded-md p-1.5 text-muted-foreground hover:bg-white/10 hover:text-foreground"
      aria-label="Search this course"
      title="Search this course"
    >
      <Search className="size-5" />
    </Link>
  )
}
