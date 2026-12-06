import type { Schemas } from './types'

type Status = Schemas['search.Status']

/** Files are being read or texts embedded. */
export const indexing = (s?: Status) => !!s && (s.syncing || (s.embedded ?? 0) < (s.texts ?? 0))
