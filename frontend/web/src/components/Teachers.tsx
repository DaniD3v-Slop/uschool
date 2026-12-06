// The user's teachers of one subject (AI-written): full name, WebUntis code and a chat with their school account.
import { Loader2, MessageSquare } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { useTeachers } from '@/lib/teachers'
import type { Subject } from '@/lib/subjects'
import { useOpenChat } from '@/routes/chats'

export function Teachers({ subject }: { subject: Subject }) {
  const teachers = useTeachers()
  const { open, opening } = useOpenChat()
  const codes = teachers.codes.filter((c) => teachers.subject(c)?.id === subject.id)
  if (!codes.length) return <p className="text-sm text-muted-foreground">No lessons in the next two weeks</p>

  return (
    <ul className="space-y-1 text-sm">
      {codes.map((code) => {
        const t = teachers.get(code)
        return (
          <li key={code} className="flex items-center gap-3">
            <span className="w-16 shrink-0 font-mono text-(--subject-text)">{code}</span>
            <span className="min-w-0 flex-1 truncate">{t?.name ?? code}</span>
            {t?.person && (
              <Button variant="ghost" size="icon-xs" disabled={!!opening} onClick={() => void open(t.person!)} title={`Chat with ${t.name}`} aria-label={`Chat with ${t.name}`}>
                {opening === t.person ? <Loader2 className="animate-spin" /> : <MessageSquare />}
              </Button>
            )}
          </li>
        )
      })}
    </ul>
  )
}
