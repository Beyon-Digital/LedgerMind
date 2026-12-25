// Making a backup, and saying what is in one.

import { createHash } from "node:crypto";
import { readdir, readFile, rename, rm, mkdir, stat } from "node:fs/promises";
import { join } from "node:path";
import { ABOUT, BadBackup, verify, Writer, type Contents } from "./archive.ts";
import { guarded } from "./giveup.ts";
import { DATABASES, major, run, withServer } from "./postgres.ts";

export const KEY_FILE = "ai-records-key";
const FORMAT = 1;

/** Whether the key that opens the AI records is in the file. `none`: the
 * workspace had no key, so there are no records to open. */
export type KeyPlace = "included" | "left_out" | "none";

export interface About {
  format: number;
  app: string;
  made_at: string;
  workspace: string;
  postgres: number;
  ai_records_key: KeyPlace;
  /** Tells whether a key found elsewhere is the one; it reveals nothing of it. */
  ai_records_key_id: string | null;
}

export type Progress = (step: "books" | "files" | "checking") => void;

export async function keyId(folder: string): Promise<string | null> {
  const key = await readFile(join(folder, KEY_FILE), "utf8").catch(() => null);
  if (key === null) return null;
  return createHash("sha256")
    .update(`ledgermind/ai-records-key/v1\0${key.trim()}`)
    .digest("hex")
    .slice(0, 32);
}

async function* files(folder: string, prefix: string): AsyncGenerator<[string, string]> {
  const list = await readdir(folder, { withFileTypes: true }).catch(
    (error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return [];
      throw error;
    },
  );
  for (const item of list.sort((a, b) => (a.name < b.name ? -1 : 1))) {
    const path = join(folder, item.name);
    if (item.isDirectory()) yield* files(path, `${prefix}/${item.name}`);
    else if (item.isFile()) yield [`${prefix}/${item.name}`, path];
  }
}

export async function backup(options: {
  dataDir: string;
  file: string;
  workspace: string;
  app: string;
  includeKey: boolean;
  progress?: Progress;
}): Promise<{ about: About; size: number }> {
  const { dataDir, file, progress = () => undefined } = options;
  const work = join(dataDir, "backup-work");
  const partial = `${file}.partial`;
  await rm(work, { recursive: true, force: true });
  await mkdir(work, { recursive: true, mode: 0o700 });
  let writer: Writer | null = null;
  const tidy = async () => {
    await writer?.abandon();
    await rm(partial, { force: true });
    await rm(work, { recursive: true, force: true });
  };
  return guarded(tidy, async () => {
    try {
      progress("books");
      // Both at once. The app writes the two databases one after the other and
      // recovers from a stop in between, so two dumps that begin together are a
      // state it can always continue from.
      const postgres = await withServer(dataDir, async (server) => {
        const dumps = await Promise.allSettled(
          DATABASES.map((name) =>
            run(server, "pg_dump", ["-Fc", "-w", "-f", join(work, `${name}.dump`), "-d", name]),
          ),
        );
        const failed = dumps.find((dump) => dump.status === "rejected");
        if (failed) throw failed.reason;
        return major(server.bin);
      });

      const id = await keyId(dataDir);
      const about: About = {
        format: FORMAT,
        app: options.app,
        made_at: new Date().toISOString(),
        workspace: options.workspace,
        postgres,
        ai_records_key: id === null ? "none" : options.includeKey ? "included" : "left_out",
        ai_records_key_id: id,
      };
      progress("files");
      await rm(partial, { force: true });
      writer = await Writer.create(partial);
      await writer.text(ABOUT, JSON.stringify(about, null, 2));
      for (const name of DATABASES)
        await writer.copy(`books/${name}.dump`, join(work, `${name}.dump`));
      if (about.ai_records_key === "included") await writer.copy(KEY_FILE, join(dataDir, KEY_FILE));
      // After the books: every document they name is already there.
      for await (const [name, path] of files(join(dataDir, "media"), "media"))
        await writer.copy(name, path);
      await writer.finish();
      writer = null;

      progress("checking");
      await inspect(partial, options.app);
      await rename(partial, file);
      return { about, size: (await stat(file)).size };
    } finally {
      await tidy();
    }
  });
}

const versionOf = (text: string) => text.split(/[.-]/).slice(0, 3).map(Number);
const newer = (a: string, b: string) => {
  const [x, y] = [versionOf(a), versionOf(b)];
  for (let i = 0; i < 3; i += 1) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0);
  return false;
};

/** Read all of a backup and say what it is, or why it cannot be used. */
export async function inspect(
  file: string,
  app: string,
): Promise<{ about: About; contents: Contents }> {
  const { about: raw, contents } = await verify(file);
  const about = raw as About;
  if (
    typeof about?.format !== "number" ||
    typeof about.app !== "string" ||
    typeof about.workspace !== "string" ||
    Number.isNaN(Date.parse(about.made_at))
  )
    throw new BadBackup("This is not a LedgerMind backup.");
  if (about.format > FORMAT || newer(about.app, app))
    throw new BadBackup("This backup was made by a newer LedgerMind. Update the app first.");
  for (const name of DATABASES)
    if (!contents[`books/${name}.dump`]) throw new BadBackup("This backup has no books in it.");
  if ((about.ai_records_key === "included") !== Object.hasOwn(contents, KEY_FILE))
    throw new BadBackup("This backup is damaged or incomplete.");
  return { about, contents };
}
