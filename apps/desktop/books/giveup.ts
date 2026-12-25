// What to undo when the app goes away in the middle of the work.

const undo = new Set<() => Promise<unknown>>();

/** Run `work`, and `cleanup` if the app goes away before it is done. */
export async function guarded<T>(
  cleanup: () => Promise<unknown>,
  work: () => Promise<T>,
): Promise<T> {
  undo.add(cleanup);
  try {
    return await work();
  } finally {
    undo.delete(cleanup);
  }
}

/** The last one begun is undone first. */
export async function giveUp(): Promise<void> {
  for (const cleanup of [...undo].reverse()) await cleanup().catch(() => undefined);
}
