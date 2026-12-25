// The books as files that any other program opens: a folder for each workspace,
// with the journal and the accounts ready to read, every table as it is stored,
// and the documents.

import { cp, mkdir, rename, rm, stat } from "node:fs/promises";
import { join } from "node:path";
import { guarded } from "./giveup.ts";
import { query, run, withServer, type Server } from "./postgres.ts";

/** A name a folder can have on every system. */
export const folderName = (name: string) =>
  name
    // eslint-disable-next-line no-control-regex
    .replace(/[\\/:*?"<>|\0-\x1f]+/g, " ")
    .replace(/\s+/g, " ")
    .slice(0, 80)
    .replace(/^[. ]+|[. ]+$/g, "") || "Workspace";

const quoted = (name: string) => `"${name.replaceAll('"', '""')}"`;
const literal = (text: string) => `'${text.replaceAll("'", "''")}'`;

const READABLE: { file: string; needs: string[]; sql: string }[] = [
  {
    file: "Journal.csv",
    needs: ["book_journal_lines", "book_journals", "chart_of_accounts"],
    sql: `SELECT l.accounting_date AS "Date", j.head_seq AS "Entry", l.ordinal AS "Line",
            l.account_number AS "Account number", a.account_name AS "Account",
            j.description AS "Description", l.debit_amount AS "Debit",
            l.credit_amount AS "Credit", l.currency AS "Currency",
            l.functional_debit AS "Debit in book currency",
            l.functional_credit AS "Credit in book currency",
            l.functional_currency AS "Book currency"
          FROM book_journal_lines l
          JOIN book_journals j ON j.id = l.journal_id
          JOIN chart_of_accounts a ON a.id = l.account_id
          ORDER BY l.book_id, j.head_seq, l.ordinal`,
  },
];

/** One query to one CSV file, written by `psql` itself so amounts keep every
 * digit the database holds. */
const toCsv = (server: Server, database: string, sql: string, file: string) =>
  run(server, "psql", [
    "-X",
    "-q",
    "-v",
    "ON_ERROR_STOP=1",
    "-d",
    database,
    "-c",
    `COPY (${sql}) TO STDOUT WITH (FORMAT csv, HEADER true)`,
    "-o",
    file,
  ]);

async function workspace(server: Server, schema: string, folder: string): Promise<number> {
  // Sealed values (bank details, records of AI calls) are bytes and are left out.
  const listed = await query(
    server,
    "tenant_pool",
    `SELECT json_agg(json_build_array(t.table_name, t.columns) ORDER BY t.table_name) FROM (
       SELECT c.table_name, json_agg(c.column_name ORDER BY c.ordinal_position) AS columns
       FROM information_schema.columns c
       JOIN information_schema.tables b USING (table_schema, table_name)
       WHERE c.table_schema = ${literal(schema)} AND b.table_type = 'BASE TABLE'
         AND c.data_type <> 'bytea'
       GROUP BY c.table_name) t`,
  );
  const tables = new Map(JSON.parse(listed || "[]") as [string, string[]][]);
  const everything = join(folder, "All data");
  await mkdir(everything, { recursive: true });
  const at = `${quoted(schema)}.`;
  for (const { file, needs, sql } of READABLE)
    if (needs.every((name) => tables.has(name)))
      await toCsv(
        server,
        "tenant_pool",
        sql.replace(
          /\b(FROM|JOIN) (\w+)/g,
          (_, word: string, name: string) => `${word} ${at}${name}`,
        ),
        join(folder, file),
      );
  for (const [name, columns] of tables)
    await toCsv(
      server,
      "tenant_pool",
      `SELECT ${columns.map(quoted).join(", ")} FROM ${at}${quoted(name)}`,
      join(everything, `${folderName(name)}.csv`),
    );
  return tables.size;
}

export async function exportBooks(options: {
  dataDir: string;
  /** The folder the person picked; a new folder is made in it. */
  into: string;
  name: string;
  progress?: (step: "books" | "files") => void;
}): Promise<{ folder: string }> {
  const { dataDir, into, name, progress = () => undefined } = options;
  const day = new Date().toISOString().slice(0, 10);
  const base = join(into, `${folderName(name)} export ${day}`);
  let folder = base;
  for (let n = 2; await stat(folder).catch(() => null); n += 1) folder = `${base} (${n})`;
  const partial = `${folder} (unfinished)`;
  await rm(partial, { recursive: true, force: true });
  await mkdir(partial, { mode: 0o700 });
  const tidy = () => rm(partial, { recursive: true, force: true });
  return guarded(tidy, async () => {
    try {
      progress("books");
      await withServer(dataDir, async (server) => {
        const listed = await query(
          server,
          "global_catalog",
          `SELECT json_agg(json_build_array(name, target_schema_name) ORDER BY created_at, id)
         FROM global_catalog.tenants WHERE status = 'ACTIVE'`,
        );
        const found = JSON.parse(listed || "[]") as [string, string][];
        const used = new Set<string>();
        for (const [title, schema] of found) {
          // The first one is the workspace the person named in the app.
          const wanted = folderName(schema === found[0]![1] ? name : title);
          let own = wanted;
          for (let n = 2; used.has(own.toLowerCase()); n += 1) own = `${wanted} ${n}`;
          used.add(own.toLowerCase());
          await workspace(server, schema, join(partial, own));
        }
      });
      progress("files");
      await cp(join(dataDir, "media"), join(partial, "Documents"), {
        recursive: true,
      }).catch((error: NodeJS.ErrnoException) => {
        if (error.code !== "ENOENT") throw error;
      });
      await rename(partial, folder);
      return { folder };
    } finally {
      await tidy();
    }
  });
}
