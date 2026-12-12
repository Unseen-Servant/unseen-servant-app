import type { IndexStatusSummary, SyncAction, SyncPreferences } from './types';

// What a status check should do with the library's pending changes. One
// fixed rule: what happened on disk (a book renamed or moved, a book gone,
// a stale selection) is applied without asking; what costs embedding work
// or drops a book's chunks (books to add, to remove, to update) waits for
// [sync]. A book whose folder can't be reached is neither: sync can't act on
// it, and the library-folder note reports an unplugged drive.
export function decideSyncAction(
  summary: IndexStatusSummary,
  prefs: SyncPreferences,
  userTriggered: boolean
): SyncAction {
  if (prefs.backgroundCheckInterval === 0 && !userTriggered) {
    return { kind: 'noop' };
  }

  const { add, remove, update, rename, auto_remove, stale } = summary;
  if (add + remove + update > 0) {
    return { kind: 'prompt', counts: { add, remove, update } };
  }
  if (rename + auto_remove + stale > 0) {
    return { kind: 'silent' };
  }
  return { kind: 'noop' };
}
