#!/usr/bin/env node
// Stands in for `ledgermind-local` in the tests: it makes and opens a database
// in a data folder, serves the two routes a restore asks, and stops when its
// stdin closes, the way the real one does.
import { execFileSync, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { createServer } from "node:http";
import { createServer as probe } from "node:net";
import { existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

process.env.LC_ALL = "C";
const dir = process.argv[process.argv.indexOf("--data-dir") + 1];
const bin = process.env.TEST_PG_BIN;
const pg = join(dir, "pg");
const data = join(pg, "data");
const secret = await new Promise((resolve) =>
  createInterface({ input: process.stdin }).once("line", resolve),
);
if (process.env.LEDGERMIND_WORKSPACE_COUNTRY) {
  console.error("failed: the person's choices reached a restore");
  process.exit(1);
}

mkdirSync(join(pg, "install"), { recursive: true });
if (!existsSync(join(pg, "install", "18.6.0"))) {
  mkdirSync(join(pg, "install", "18.6.0"));
  symlinkSync(bin, join(pg, "install", "18.6.0", "bin"));
}
const credentials = join(dir, "pg-credentials.json");
if (!existsSync(credentials))
  writeFileSync(
    credentials,
    JSON.stringify({ username: "postgres", password: randomUUID() }),
  );
const { password } = JSON.parse(readFileSync(credentials, "utf8"));
const fresh = !existsSync(data);
if (fresh) {
  writeFileSync(join(pg, ".pgpass"), password);
  execFileSync(join(bin, "initdb"), [
    ...["-D", data, "-U", "postgres", "--auth=scram-sha-256", "-E", "UTF8", "--locale=C"],
    `--pwfile=${join(pg, ".pgpass")}`,
  ]);
}
if (!existsSync(join(dir, "ai-records-key")))
  writeFileSync(join(dir, "ai-records-key"), `key-${Math.random()}`);
const port = await new Promise((resolve) => {
  const server = probe();
  server.listen(0, "127.0.0.1", () => {
    const { port } = server.address();
    server.close(() => resolve(port));
  });
});
const control = (...args) =>
  spawnSync(join(bin, "pg_ctl"), [...args, "-w", "-D", data], { stdio: "ignore" }).status === 0;
if (
  !control(
    ...["start", "-l", join(pg, "log"), "-o"],
    `-p ${port} -c listen_addresses=127.0.0.1 -c unix_socket_directories=`,
  )
) {
  console.error("failed: the database did not start");
  process.exit(1);
}
const psql = (database, sql) =>
  execFileSync(
    join(bin, "psql"),
    [
      ...["-X", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-h", "127.0.0.1", "-p", String(port)],
      ...["-U", "postgres", "-d", database, "-c", sql],
    ],
    { env: { ...process.env, PGPASSWORD: password } },
  )
    .toString()
    .trim();
if (fresh) {
  psql("postgres", "CREATE DATABASE global_catalog");
  psql("postgres", "CREATE DATABASE tenant_pool");
  psql(
    "global_catalog",
    `CREATE SCHEMA global_catalog;
     CREATE EXTENSION "uuid-ossp";
     CREATE TABLE global_catalog.tenants (id uuid PRIMARY KEY DEFAULT uuid_generate_v4(),
       name text, target_schema_name text, status text DEFAULT 'ACTIVE',
       created_at timestamptz DEFAULT now());
     CREATE TABLE global_catalog.ai_record_keys (scope_id text, ciphertext bytea);
     INSERT INTO global_catalog.tenants (name, target_schema_name) VALUES ('Local Workspace', 'tenant_local');`,
  );
  psql(
    "tenant_pool",
    `CREATE EXTENSION "uuid-ossp";
     CREATE SCHEMA tenant_local; SET search_path = tenant_local, public;
     CREATE TABLE chart_of_accounts (id uuid PRIMARY KEY, account_number text, account_name text);
     CREATE TABLE book_journals (id uuid PRIMARY KEY, head_seq bigint, description text);
     CREATE TABLE book_journal_lines (id uuid PRIMARY KEY DEFAULT uuid_generate_v4(), book_id uuid,
       journal_id uuid, ordinal int, account_id uuid, account_number text, accounting_date date,
       debit_amount numeric(28,4), credit_amount numeric(28,4), currency char(3),
       functional_debit numeric(28,4), functional_credit numeric(28,4), functional_currency char(3));
     CREATE TABLE bank_details (id int, label text, sealed bytea);`,
  );
}
let names;
try {
  names = psql("global_catalog", "SELECT name FROM global_catalog.tenants").split("\n");
} catch {
  control("stop", "-m", "fast");
  console.error("failed: the books are not readable");
  process.exit(1);
}
const server = createServer((request, response) => {
  const body = request.url.endsWith("/session")
    ? { token: request.headers["x-ledgermind-launch"] === secret ? "t" : "" }
    : { workspaces: request.headers.authorization === "Bearer t" ? names : [] };
  response.end(JSON.stringify(body));
});
server.listen(0, "127.0.0.1", () => {
  const origin = `http://127.0.0.1:${server.address().port}`;
  writeFileSync(join(dir, "server.json"), JSON.stringify({ pid: process.pid, origin }));
});
process.stdin.on("close", () => {
  control("stop", "-m", "fast");
  process.exit(0);
});
