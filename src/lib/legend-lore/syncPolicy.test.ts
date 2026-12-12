import { describe, expect, it } from 'vitest';
import { decideSyncAction } from './syncPolicy';
import { DEFAULT_SYNC_PREFERENCES, type IndexStatusSummary } from './types';

function summary(overrides: Partial<IndexStatusSummary> = {}): IndexStatusSummary {
  return {
    add: 0, remove: 0, auto_remove: 0, rename: 0, update: 0,
    up_to_date: 10, errors: 0, stale: 0, outdated: 0,
    ...overrides,
  };
}

const prefs = DEFAULT_SYNC_PREFERENCES;
const never = { ...prefs, backgroundCheckInterval: 0 as const };
const noCounts = { add: 0, remove: 0, update: 0 };

describe('decideSyncAction', () => {
  it('does nothing when the library is up to date', () => {
    expect(decideSyncAction(summary(), prefs, false)).toEqual({ kind: 'noop' });
    expect(decideSyncAction(summary(), prefs, true)).toEqual({ kind: 'noop' });
  });

  it("ignores outdated books: re-extraction is reindex-all's job, not sync's", () => {
    expect(decideSyncAction(summary({ outdated: 5 }), prefs, true)).toEqual({ kind: 'noop' });
  });

  it.each([['rename', { rename: 2 }], ['auto_remove', { auto_remove: 2 }], ['stale', { stale: 2 }]])(
    'applies a disk event (%s) without asking',
    (_name, filled) => {
      expect(decideSyncAction(summary(filled), prefs, false)).toEqual({ kind: 'silent' });
    },
  );

  it.each([['add', { add: 2 }], ['remove', { remove: 2 }], ['update', { update: 2 }]])(
    'asks before embedding work or dropping chunks (%s)',
    (_name, filled) => {
      expect(decideSyncAction(summary(filled), prefs, false)).toEqual({
        kind: 'prompt',
        counts: { ...noCounts, ...filled },
      });
    },
  );

  it('asks for the asking buckets only; the disk events ride along with the sync', () => {
    const action = decideSyncAction(summary({ rename: 4, add: 1 }), prefs, false);
    expect(action).toEqual({ kind: 'prompt', counts: { ...noCounts, add: 1 } });
  });

  it('never checks in the background when the interval is 0', () => {
    expect(decideSyncAction(summary({ add: 3, rename: 1 }), never, false)).toEqual({ kind: 'noop' });
  });

  it('still answers a user-triggered check when the interval is 0', () => {
    expect(decideSyncAction(summary({ add: 3 }), never, true)).toEqual({
      kind: 'prompt',
      counts: { ...noCounts, add: 3 },
    });
  });

  it('never prompts for books whose folder cannot be reached: sync cannot act on them', () => {
    expect(decideSyncAction(summary({ errors: 2 }), prefs, false)).toEqual({ kind: 'noop' });
    expect(decideSyncAction(summary({ rename: 1, errors: 2 }), prefs, false)).toEqual({ kind: 'silent' });
  });
});
