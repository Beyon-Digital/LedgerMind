// Putting other books in a workspace's place, and taking a workspace away.
//
// The books are four things in the data folder. Moving them aside and moving
// the others in are renames, written down first in a journal: whatever stops
// the work, the next start either finishes it or puts everything back.

import { mkdir, readdir, readFile, rename, rm, stat, writeFile } from "node:fs/promises";
import { basename, dirname, join } from "node:path";
import { KEY_FILE } from "./backup.ts";
import { runningPort } from "./postgres.ts";

export const PARTS = ["pg", "media", "pg-credentials.json", KEY_FILE] as const;
export const JOURNAL = "books-swap.json";
/** Where a restore is prepared. */
export const INCOMING = "incoming-books";
/** The books that were replaced last. */
export const EARLIER = "earlier-books";
const LEAVING = "leaving-books";

interface Journal {
  /** `moving`: put everything back. `moved`: only the tidying is left. */
  stage: "moving" | "moved";
  from: string;
  /** What was there before. */
  had: string[];
}

const exists = (path: string) =>
  stat(path).then(
    () => true,
    () => false,
  );

async function note(dataDir: string, journal: Journal): Promise<void> {
  const path = join(dataDir, JOURNAL);
  await writeFile(`${path}.new`, JSON.stringify(journal), { flush: true });
  await rename(`${path}.new`, path);
}

async function finish(dataDir: string, from: string): Promise<void> {
  const leaving = join(dataDir, LEAVING);
  // The earlier books are replaced below, and only while the ones to keep in
  // their stead still wait: after a stop later than that they are already them.
  if (from !== EARLIER) await rm(join(dataDir, from), { recursive: true, force: true });
  if (await exists(leaving)) {
    await rm(join(dataDir, EARLIER), { recursive: true, force: true });
    if ((await readdir(leaving)).length) await rename(leaving, join(dataDir, EARLIER));
    else await rm(leaving, { recursive: true, force: true });
  }
  await rm(join(dataDir, JOURNAL), { force: true });
}

async function putBack(dataDir: string, { from, had }: Journal): Promise<void> {
  const [leaving, incoming] = [join(dataDir, LEAVING), join(dataDir, from)];
  await mkdir(incoming, { recursive: true });
  for (const part of PARTS) {
    const here = join(dataDir, part);
    const aside = join(leaving, part);
    const arrived = had.includes(part) ? await exists(aside) : true;
    if (arrived && (await exists(here))) await rename(here, join(incoming, part));
    if (await exists(aside)) await rename(aside, here);
  }
  await rm(leaving, { recursive: true, force: true });
  await rm(join(dataDir, JOURNAL), { force: true });
}

/** After a stop in the middle of a swap. Does nothing when there was none.
 * `opening`: the books are about to be opened. The right ones are in place once
 * the journal says so, and leftovers that cannot be deleted now must not keep
 * the person out; the journal stays, so a later start tries again. Another swap
 * must not begin before that is done: it would lose the books set aside. */
export async function recover(
  dataDir: string,
  opening = false,
): Promise<"nothing" | "put_back" | "finished" | "untidy"> {
  const raw = await readFile(join(dataDir, JOURNAL), "utf8").catch(() => null);
  if (raw === null) return "nothing";
  const journal = JSON.parse(raw) as Journal;
  if (journal.from !== INCOMING && journal.from !== EARLIER) throw new Error("Unknown journal.");
  if (journal.stage === "moved") {
    try {
      await finish(dataDir, journal.from);
    } catch (error) {
      if (!opening) throw error;
      return "untidy";
    }
    return "finished";
  }
  await putBack(dataDir, journal);
  return "put_back";
}

/** Put the books in `from` in place. The ones that were there are kept as the
 * earlier books, replacing whatever was kept before. */
export async function swap(
  dataDir: string,
  from: typeof INCOMING | typeof EARLIER,
  /** For tests: runs before each move. */
  before: (step: string) => unknown = () => undefined,
): Promise<void> {
  await recover(dataDir);
  if (await runningPort(dataDir)) throw new Error("Close the books first.");
  const [incoming, leaving] = [join(dataDir, from), join(dataDir, LEAVING)];
  if (!(await exists(join(incoming, "pg", "data"))))
    throw new Error("There are no books to put in place.");
  const had: string[] = [];
  for (const part of PARTS) if (await exists(join(dataDir, part))) had.push(part);
  await rm(leaving, { recursive: true, force: true });
  await mkdir(leaving, { mode: 0o700 });
  const journal: Journal = { stage: "moving", from, had };
  await note(dataDir, journal);
  try {
    for (const part of had) {
      await before(`out ${part}`);
      await rename(join(dataDir, part), join(leaving, part));
    }
    for (const part of PARTS)
      if (await exists(join(incoming, part))) {
        await before(`in ${part}`);
        await rename(join(incoming, part), join(dataDir, part));
      }
    await before("done");
    await note(dataDir, { ...journal, stage: "moved" });
  } catch (error) {
    await putBack(dataDir, journal);
    throw error;
  }
  await before("tidy");
  // The books are in place and the journal says so: the next start tidies.
  await finish(dataDir, from).catch(() => undefined);
}

/** Delete the books kept from before the last restore. */
export async function forgetEarlier(dataDir: string): Promise<void> {
  await rm(join(dataDir, EARLIER), { recursive: true, force: true });
}

/** Files in the first workspace's folder that belong to it. That folder is also
 * the app's own, so everything else in it stays. */
const OWNED =
  /^(pg|media|backup-work|incoming-books|earlier-books|leaving-books|books-swap\.json(\.new)?|pg-credentials\.json|ai-records-key|pg-owner\.json|server\.json|cloud-session\.json(\.new)?|gmail-session\.json(\.new)?|mcp-access|mcp-secret|launch-secret|agent-work|agent-device[0-9a-zA-Z-]*\.json)$/;

/** Take a workspace on this computer away, for good. Everything is moved out of
 * its place first, the database before the rest: whatever stops the deleting,
 * there are no half-deleted books here to open, and new ones begun meanwhile are
 * not in its way. */
export async function remove(dataDir: string, first: boolean): Promise<void> {
  if (await runningPort(dataDir)) throw new Error("Close the books first.");
  const around = first ? dataDir : dirname(dataDir);
  if (!first && (basename(around) !== "workspaces" || !/^local-\d+$/.test(basename(dataDir))))
    throw new Error("That is not a workspace folder.");
  const leaving = join(around, `removing-${Date.now()}`);
  if (!first) {
    if (await exists(dataDir)) await rename(dataDir, leaving);
  } else {
    const names = (await readdir(dataDir).catch(() => [])).filter((name) => OWNED.test(name));
    await mkdir(leaving, { recursive: true, mode: 0o700 });
    for (const name of names.sort((a, b) => Number(b === "pg") - Number(a === "pg")))
      await rename(join(dataDir, name), join(leaving, name));
  }
  // And what an earlier removal could not delete.
  for (const name of await readdir(around).catch(() => []))
    if (/^removing-\d+$/.test(name)) await rm(join(around, name), { recursive: true, force: true });
}
