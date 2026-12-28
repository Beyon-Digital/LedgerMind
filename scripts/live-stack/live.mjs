// The live stack from one place. `node scripts/live-stack/live.mjs` lists the
// commands; docs/finance-os/operations/live-walkthrough.md explains them.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { API, ISSUER, MAIL, WEB, ask, call, person } from "./api.mjs";
import { PORT as PHONE_PORT, phoneKey, phoneSettings, relay } from "./phone.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../..");
// Ignored by git: binaries, generated settings, the sign-in key, recorded mail.
const LIVE = path.join(ROOT, "out/live-stack");
const BIN = path.join(LIVE, "bin");
const IMAGE = process.env.LIVE_RUNTIME_IMAGE ?? "ledgermind-live-runtime:trixie";
const SERVERS = ["core", "core-worker"];

/** Who people sign in with: the stand-in, or the auth service `signIn` kept. */
const SIGN_IN = path.join(LIVE, "sign-in.json");
const signInWith = fs.existsSync(SIGN_IN)
  ? JSON.parse(fs.readFileSync(SIGN_IN, "utf8"))
  : { issuer: ISSUER, audience: "ledgermind-live", web: "ledgermind-web-live", phone: null };

function fail(text) {
  console.error(text);
  process.exit(1);
}

const compose = (args, options = {}) =>
  spawnSync("docker", ["compose", "-f", path.join(HERE, "compose.yml"), ...args], {
    stdio: "inherit",
    env: {
      ...process.env,
      LIVE_DIR: LIVE,
      LIVE_RUNTIME_IMAGE: IMAGE,
      LIVE_ISSUER: signInWith.issuer,
      LIVE_AUDIENCE: signInWith.audience,
    },
    ...options,
  });

function composed(args) {
  const { status } = compose(args);
  if (status !== 0) fail(`docker compose ${args[0]} did not finish.`);
}

/** Write a settings file once. Values are never printed, and never replaced:
 * a new key could not open what the old one sealed. */
function settings(name, values) {
  const file = path.join(LIVE, name);
  if (fs.existsSync(file)) return;
  const text = Object.entries(values)
    .map(([key, value]) => `${key}=${value}\n`)
    .join("");
  fs.writeFileSync(file, text, { mode: 0o600 });
}

function prepare() {
  for (const folder of ["bin", "issuer", "mail"])
    fs.mkdirSync(path.join(LIVE, folder), { recursive: true, mode: 0o700 });
  const hex = (bytes) => crypto.randomBytes(bytes).toString("hex");
  const key = () => crypto.randomBytes(32).toString("base64");
  const files = ["db.env", "mail.env", "core.env"];
  const there = files.filter((name) => fs.existsSync(path.join(LIVE, name)));
  if (there.length && there.length < files.length)
    fail(
      `${LIVE} holds only ${there.join(", ")}. Run remove --yes and start again: the files belong together.`,
    );
  if (there.length) return;
  const database = hex(24);
  const mail = hex(24);
  settings("db.env", { POSTGRES_PASSWORD: database });
  settings("mail.env", { MAIL_GATEWAY_TOKEN: mail });
  settings("core.env", {
    GLOBAL_CATALOG_PASSWORD: database,
    TENANT_POOL_PASSWORD: database,
    JWT_SIGNING_SECRET: hex(32),
    ADMIN_SECRETS_KEY: key(),
    FINANCE_SECRETS_KEY: key(),
    DOCUMENT_LINK_SECRET: hex(32),
    MAIL_GATEWAY_TOKEN: mail,
    AZURE_STORAGE_ACCOUNT_KEY: key(),
  });
}

/** Keep a real auth service's settings, or go back to the stand-in. Its clients
 * are public (PKCE), so nothing here is a secret. The next `up`, `web` and
 * `phone-build` use them. People of one sign-in are strangers to the other. */
function signIn([issuer, audience, webClient, phoneClient]) {
  if (issuer === "stand-in") fs.rmSync(SIGN_IN, { force: true });
  else {
    if (!issuer?.startsWith("https://") || !audience || !webClient || !phoneClient)
      fail(
        "Usage: sign-in stand-in | sign-in <https issuer> <audience> <web client> <phone client>",
      );
    const kept = { issuer, audience, web: webClient, phone: phoneClient };
    fs.writeFileSync(SIGN_IN, JSON.stringify(kept, null, 2));
  }
  console.log("Kept. Run up, then web, and build the phone app again.");
}

/** Whether a file is an x86-64 Linux program. */
function isLinuxAmd64(file) {
  const head = Buffer.alloc(20);
  const handle = fs.openSync(file, "r");
  fs.readSync(handle, head, 0, 20, 0);
  fs.closeSync(handle);
  return (
    head.subarray(0, 4).equals(Buffer.from("\x7fELF", "latin1")) &&
    head[4] === 2 &&
    head.readUInt16LE(18) === 0x3e
  );
}

function binaries(folder) {
  if (!folder || !fs.existsSync(folder)) fail("Give the folder the artifact was downloaded to.");
  const found = fs
    .readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile());
  const sources = SERVERS.map((name) => {
    const matches = found.filter((e) => e.name === name);
    if (matches.length !== 1)
      fail(`${folder} holds ${matches.length} files named ${name}; one is needed.`);
    const file = path.join(matches[0].parentPath, name);
    if (!isLinuxAmd64(file)) fail(`${file} is not an x86-64 Linux program.`);
    return [name, file];
  });
  fs.mkdirSync(BIN, { recursive: true, mode: 0o700 });
  for (const [name, file] of sources) {
    // A new file, so a server that is running keeps the one it started from.
    const next = path.join(BIN, `.${name}.next`);
    fs.copyFileSync(file, next);
    fs.chmodSync(next, 0o755);
    fs.renameSync(next, path.join(BIN, name));
    const sum = crypto
      .createHash("sha256")
      .update(fs.readFileSync(path.join(BIN, name)))
      .digest("hex");
    console.log(`${name}  ${sum}`);
  }
}

const image = () =>
  spawnSync("docker", ["image", "inspect", IMAGE], { stdio: "ignore" }).status === 0;

async function answering(url, seconds) {
  const until = Date.now() + seconds * 1000;
  while (Date.now() < until) {
    try {
      if ((await fetch(url, { signal: AbortSignal.timeout(3000) })).ok) return true;
    } catch {
      // Not up yet.
    }
    await new Promise((done) => setTimeout(done, 1000));
  }
  return false;
}

async function up() {
  for (const name of SERVERS)
    if (!fs.existsSync(path.join(BIN, name)))
      fail(`No server binaries yet. Run: node scripts/live-stack/live.mjs binaries <folder>`);
  if (!image())
    fail(
      `The image ${IMAGE} is not on this computer. Make it once with:\n` +
        "  node scripts/live-stack/live.mjs image\nIt downloads a small Debian (about 50 MB) and compiles nothing.",
    );
  prepare();
  composed(["up", "-d", "--wait", "pod", "db", "redis", "issuer", "mail"]);
  const principal = path.join(LIVE, "worker-principal.env");
  if (!fs.existsSync(principal)) {
    console.log(
      "Setting up the databases and the worker's identity (a minute or two the first time)...",
    );
    const made = compose(
      ["run", "--rm", "--no-deps", "-T", "-e", "CORE_DEV_AUTH=1", "worker", "--register-principal"],
      {
        stdio: ["ignore", "pipe", "inherit"],
        encoding: "utf8",
      },
    );
    const id = made.stdout?.match(/[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}/)?.[0];
    if (made.status !== 0 || !id) fail("The worker could not be registered; its message is above.");
    fs.writeFileSync(principal, `FINANCE_WORKER_PRINCIPAL_ID=${id}\n`, { mode: 0o600 });
  }
  composed(["up", "-d", "core"]);
  if (!(await answering(`${API}/health`, 180)))
    fail("The API did not answer. See: node scripts/live-stack/live.mjs logs core");
  // After the API: both apply migrations when they start.
  composed(["up", "-d", "worker"]);
  console.log(
    `API ${API}\nSign-in ${signInWith.issuer}\nRecorded mail ${MAIL}\nNext: node scripts/live-stack/live.mjs seed, then web`,
  );
}

/** The web app and the operator screens, from this checkout, until Ctrl-C. */
function web() {
  const serve = (app, port, client) => {
    const cwd = path.join(ROOT, "apps", app);
    const vite = path.join(
      path.dirname(createRequire(path.join(cwd, "package.json")).resolve("vite/package.json")),
      "bin/vite.js",
    );
    return spawn(
      process.execPath,
      [vite, "--host", "127.0.0.1", "--port", String(port), "--strictPort"],
      {
        cwd,
        stdio: "inherit",
        env: {
          ...process.env,
          VITE_API_URL: API,
          VITE_AUTH_ISSUER_URL: signInWith.issuer,
          VITE_AUTH_CLIENT_ID: client,
          VITE_AUTH_AUDIENCE: signInWith.audience,
        },
      },
    );
  };
  const running = [
    serve("web", 18444, signInWith.web),
    // The operator screens have a client only in the stand-in.
    ...(signInWith.phone ? [] : [serve("admin", 18445, "ledgermind-admin-live")]),
  ];
  const stop = () => running.forEach((child) => child.kill());
  for (const child of running) child.on("exit", stop);
  for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, stop);
  console.log(
    `Web app ${WEB}${signInWith.phone ? "" : "\nOperator screens http://localhost:18445"}`,
  );
}

/** Let a real phone on this Wi-Fi in, until Ctrl-C. */
function phone() {
  relay(phoneKey(LIVE), console.log).listen(PHONE_PORT, () =>
    console.log(`A phone built with "phone-build" can reach this stack on port ${PHONE_PORT}.`),
  );
}

/** Run a build with the phone's settings in its environment; they hold the key. */
function phoneBuild([program, ...args]) {
  if (!program) fail("Usage: phone-build <command that builds the app>");
  const env = { ...process.env, ...phoneSettings(LIVE, signInWith) };
  process.exit(spawnSync(program, args, { stdio: "inherit", env }).status ?? 1);
}

function operator() {
  // The first operator cannot be made through the API: docs/admin/api-contract.md,
  // "Granting platform admin". This reaches only the stack's own database.
  const { id, name } = person("operator");
  const sql = `INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name)
      VALUES ('${id}','${id}@external.invalid','!external-auth','','') ON CONFLICT (id) DO NOTHING;
    INSERT INTO global_catalog.platform_admins (user_id, granted_by, note, role)
      VALUES ('${id}', 'live stack', 'first owner', 'owner')
      ON CONFLICT (user_id) DO UPDATE SET revoked_at = NULL, role = 'owner'`;
  const { status } = compose(
    [
      "exec",
      "-T",
      "db",
      "psql",
      "-q",
      "-v",
      "ON_ERROR_STOP=1",
      "-U",
      "postgres",
      "-d",
      "global_catalog",
    ],
    {
      stdio: ["pipe", "inherit", "inherit"],
      input: sql,
    },
  );
  if (status !== 0) fail("The operator could not be added.");
  console.log(`${name} can now open the operator screens.`);
}

/** One request as one of the people, for what has no screen yet. */
async function send([who, where, method, address, body]) {
  if (!person(who) || !where || !method || !address?.startsWith("/"))
    fail(
      "Usage: call <partner|manager|staff|client|operator> <workspace name or -> <METHOD> </path> [json | @file]",
    );
  const headers = {};
  if (where !== "-") {
    const { items } = await call(who, "GET", "/api/v2/finance/identity/entities");
    const found = items.filter((e) => e.display_name.toLowerCase().includes(where.toLowerCase()));
    if (found.length !== 1) fail(`${found.length} workspaces of ${who} are named like "${where}".`);
    headers["x-tenant-id"] = found[0].tenant_id;
    const books = await call(who, "GET", "/api/v2/finance/reads/core/books", { headers });
    headers["x-book-id"] = books.data.items[0].id;
  }
  const file = body?.startsWith("@") ? body.slice(1) : null;
  if (file) headers["x-filename"] = path.basename(file);
  const answer = await ask(who, method.toUpperCase(), address, {
    headers,
    ...(file ? { file: fs.readFileSync(file) } : body ? { body: JSON.parse(body) } : {}),
  });
  console.log(`${answer.status}\n${JSON.stringify(answer.body, null, 2)}`);
}

function remove(confirmed) {
  if (!confirmed)
    fail(
      "This deletes the live stack's containers, its two volumes (databases and files), its settings,\n" +
        "sign-in key and recorded mail. Nothing else is touched, and the binaries stay. To do it: remove --yes",
    );
  composed(["down", "--volumes", "--remove-orphans"]);
  for (const name of [
    "db.env",
    "mail.env",
    "core.env",
    "worker-principal.env",
    "issuer",
    "mail",
    "phone.key",
  ])
    fs.rmSync(path.join(LIVE, name), { recursive: true, force: true });
  console.log(`Removed. The binaries are still in ${path.relative(process.cwd(), BIN) || BIN}.`);
}

const [command, ...rest] = process.argv.slice(2);
const [argument] = rest;
const commands = {
  image: () =>
    execFileSync(
      "docker",
      [
        "build",
        "--platform",
        "linux/amd64",
        "-t",
        IMAGE,
        "-f",
        path.join(HERE, "runtime.Dockerfile"),
        HERE,
      ],
      {
        stdio: "inherit",
      },
    ),
  binaries: () => binaries(argument),
  up,
  web,
  phone,
  "sign-in": () => signIn(rest),
  "phone-build": () => phoneBuild(rest),
  seed: async () => (await import("./seed.mjs")).seed(),
  check: async () => (await import("./seed.mjs")).check(),
  call: () => send(rest),
  operator,
  status: () => composed(["ps"]),
  logs: () => composed(["logs", "--tail", "100", ...(argument ? [argument] : [])]),
  stop: () => composed(["stop"]),
  remove: () => remove(argument === "--yes"),
};
if (!Object.hasOwn(commands, command ?? ""))
  fail(`Usage: node scripts/live-stack/live.mjs <command>

  image              make the small runtime image (downloads Debian, once)
  binaries <folder>  take the servers from a downloaded CI artifact
  up                 start everything; safe to repeat
  seed               add the sample firm through the API; safe to repeat
  check              read it back and say what is wrong
  web                serve the web app and operator screens until Ctrl-C
  phone              let a real phone on this Wi-Fi in, until Ctrl-C
  sign-in ...        use a real auth service, or the stand-in again
  phone-build <cmd>  build the phone app with this stack's address in it
  call <person> <workspace or -> <METHOD> </path> [json | @file]
                     one API request, for what has no screen yet
  operator           let Olive Grant open the operator screens
  status | logs [service] | stop
  remove --yes       delete the stack and its data`);
try {
  await commands[command]();
} catch (error) {
  fail(error.message);
}
