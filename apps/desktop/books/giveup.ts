// What to undo when the app goes away in the middle of the work.

const undo = new Set<() => Promise<unknown>>();
let over = false;

/** Run `work`, and `cleanup` if the app goes away before it is done. Whatever
 * needs undoing must begin inside `work`: once the app is gone nothing new does. */
export async function guarded<T>(
  cleanup: () => Promise<unknown>,
  work: () => Promise<T>,
): Promise<T> {
  if (over) throw new Error("The app was closed.");
  undo.add(cleanup);
  try {
    return await work();
  } finally {
    undo.delete(cleanup);
  }
}

/** The last one begun is undone first. */
export async function giveUp(): Promise<void> {
  over = true;
  for (const cleanup of [...undo].reverse()) await cleanup().catch(() => undefined);
}
