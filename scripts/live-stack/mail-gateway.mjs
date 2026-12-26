// The mail gateway of the live stack: it keeps what it is given and sends
// nothing. The contract is in apps/core/src/finance/integrations/mail_gateway.rs.
// Open http://127.0.0.1:18443 to read what customers would have received.
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";

const STATE = process.env.MAIL_STATE ?? "/state";
const PORT = Number(process.env.MAIL_PORT ?? 18443);
const TOKEN = process.env.MAIL_GATEWAY_TOKEN ?? "";
if (TOKEN.length < 16) throw new Error("MAIL_GATEWAY_TOKEN is missing");

const named = (key) => `${crypto.createHash("sha256").update(key).digest("hex").slice(0, 24)}.json`;

/** Newest first. */
function kept() {
  return fs
    .readdirSync(STATE)
    .filter((name) => name.endsWith(".json"))
    .map((name) => JSON.parse(fs.readFileSync(`${STATE}/${name}`, "utf8")))
    .sort((a, b) => b.at.localeCompare(a.at));
}

function allowed(req) {
  const given = Buffer.from(req.headers.authorization ?? "");
  const wanted = Buffer.from(`Bearer ${TOKEN}`);
  return given.length === wanted.length && crypto.timingSafeEqual(given, wanted);
}

async function body(req) {
  const parts = [];
  let size = 0;
  for await (const part of req) {
    size += part.length;
    if (size > 20 * 1024 * 1024) throw new Error("too large");
    parts.push(part);
  }
  return JSON.parse(Buffer.concat(parts).toString("utf8"));
}

const escape = (text) =>
  String(text).replace(
    /[&<>"']/g,
    (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c],
  );

/** The words of an HTML mail. Repeated, because taking one tag out can leave another. */
function words(html) {
  let text = html;
  let before;
  do {
    before = text;
    text = text.replace(/<(style|script)[\s\S]*?<\/\1>/gi, "");
  } while (text !== before);
  return text.replace(/<[^>]+>/g, " ");
}

/** The text as written, with only this stack's own links made clickable. */
function readable(mail) {
  const text = mail.text ?? words(String(mail.html));
  const links = [
    ...new Set(String(mail.text ?? mail.html).match(/http:\/\/localhost:18444\/[\w/-]*/g) ?? []),
  ];
  return `<pre>${escape(text.trim())}</pre>${links.map((l) => `<p><a href="${escape(l)}">Open the link</a></p>`).join("")}`;
}

const page =
  () => `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Recorded mail</title><style>:root{color-scheme:light dark}body{font:16px/1.5 system-ui;max-width:44rem;margin:3rem auto;padding:0 1.25rem}
article{border:1px solid color-mix(in srgb,currentColor 25%,transparent);border-radius:.75rem;padding:1rem;margin:1rem 0}pre{white-space:pre-wrap;font:inherit}</style>
<h1>Recorded mail</h1><p>Nothing here was sent.</p>${
    kept()
      .map(
        (m) =>
          `<article><b>${escape(m.subject)}</b><br><small>To ${escape(m.to)}, ${escape(m.at)}</small>${readable(m)}</article>`,
      )
      .join("") || "<p>No mail yet.</p>"
  }</html>`;

http
  .createServer(async (req, res) => {
    const json = (status, value) =>
      res.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(value));
    const { pathname } = new URL(req.url, "http://127.0.0.1");
    try {
      if (req.method === "GET" && pathname === "/health") return json(200, { ok: true });
      if (req.method === "GET" && pathname === "/")
        return res
          .writeHead(200, {
            "content-type": "text/html; charset=utf-8",
            "content-security-policy": "default-src 'none'; style-src 'unsafe-inline'",
          })
          .end(page());
      if (!allowed(req)) return json(401, { error: "unauthorized" });
      // Nothing ever arrives: receiving mail needs a real mailbox.
      if (req.method === "GET" && pathname === "/inbound") return json(200, { messages: [] });
      if (req.method === "POST" && pathname === "/inbound/settle") return json(200, {});
      if (req.method === "POST" && pathname === "/send") {
        const mail = await body(req);
        if (!mail.key || !mail.to || !mail.subject || !(mail.text || mail.html))
          return json(422, { error: "incomplete" });
        const file = `${STATE}/${named(String(mail.key))}`;
        const duplicate = fs.existsSync(file);
        if (!duplicate)
          fs.writeFileSync(
            file,
            JSON.stringify({ ...mail, at: new Date().toISOString() }, null, 2),
            { mode: 0o600 },
          );
        return json(200, { ref: `recorded-${named(String(mail.key)).slice(0, 12)}`, duplicate });
      }
      return json(404, { error: "not_found" });
    } catch {
      if (!res.headersSent) json(400, { error: "invalid_request" });
    }
  })
  .listen(PORT, () => console.log(`recording mail on port ${PORT}`));
process.on("SIGTERM", () => process.exit(0));
