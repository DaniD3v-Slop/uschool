// A titled part of a page or dialog (AI-written).
export function Section({ title, className, children }: { title: React.ReactNode; className?: string; children: React.ReactNode }) {
  return (
    <section className={className}>
      <h2 className="mb-2 text-sm font-medium text-muted-foreground">{title}</h2>
      {children}
    </section>
  )
}
