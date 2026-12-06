// What a page or list shows when it has nothing to show (AI-written).
export function Empty({ children }: { children: React.ReactNode }) {
  return <p className="p-10 text-center text-muted-foreground">{children}</p>
}
