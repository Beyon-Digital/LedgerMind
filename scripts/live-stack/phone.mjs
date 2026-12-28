// Lets a real phone on the same Wi-Fi reach the live stack, whose own ports stay
// on 127.0.0.1. The stand-in sign-in has no passwords, so nothing here answers
// without a long random key in the address. The key is built into the test app
// (docs/finance-os/operations/live-walkthrough.md, "Phone").
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

export const PORT = 18446;
const TARGETS = { api: 18441, "sign-in": 18442 };
const PRIVATE = /^(?:::ffff:)?(?:127\.|10\.|192\.168\.|169\.254\.|172\.(?:1[6-9]|2\d|3[01])\.)/;
const OWN_NETWORK_V6 = /^(?:::1$|fe80:|f[cd])/i;

/** Made once and kept beside the stack's other settings, never printed. */
export function phoneKey(folder) {
  const file = path.join(folder, "phone.key");
  if (!fs.existsSync(file))
    fs.writeFileSync(file, crypto.randomBytes(32).toString("base64url"), { mode: 0o600 });
  return fs.readFileSync(file, "utf8").trim();
}

/** What the phone build needs, by this Mac's name so a new address breaks nothing. */
export function phoneSettings(folder, signIn) {
  const host = execFileSync("scutil", ["--get", "LocalHostName"], { encoding: "utf8" }).trim();
  const base = `http://${host}.local:${PORT}/${phoneKey(folder)}`;
  return {
    EXPO_PUBLIC_API_BASE_URL: `${base}/api`,
    EXPO_PUBLIC_AUTH_ISSUER_URL: signIn.phone ? signIn.issuer : `${base}/sign-in`,
    EXPO_PUBLIC_AUTH_CLIENT_ID: signIn.phone ?? "ledgermind-mobile-live",
    EXPO_PUBLIC_AUTH_AUDIENCE: signIn.audience,
  };
}

/** Where a request goes, or null for anything without the key. */
export function route(url, key) {
  const [, given = "", name = "", rest = ""] =
    /^\/([^/?]*)\/(api|sign-in)(\/.*)$/.exec(url ?? "") ?? [];
  const hash = (text) => crypto.createHash("sha256").update(text).digest();
  return crypto.timingSafeEqual(hash(given), hash(key)) && TARGETS[name]
    ? { port: TARGETS[name], path: rest }
    : null;
}

/** One line for each request, so a phone that shows nothing can be told apart
 * from a phone that never got here. The key and any query stay out of it. */
function note(log, req, res, to) {
  const started = Date.now();
  const what = to ? `${req.method} ${to.path.split("?")[0]}` : "refused: no key, or not this Wi-Fi";
  res.on("close", () =>
    log(
      `${new Date().toISOString()} ${what} ${res.writableFinished ? res.statusCode : "dropped"} ${Date.now() - started}ms`,
    ),
  );
}

export function relay(key, log = () => undefined) {
  return http.createServer((req, res) => {
    const from = req.socket.remoteAddress ?? "";
    const to = PRIVATE.test(from) || OWN_NETWORK_V6.test(from) ? route(req.url, key) : null;
    note(log, req, res, to);
    if (!to) return res.writeHead(404).end();
    const onward = http.request(
      {
        host: "127.0.0.1",
        port: to.port,
        path: to.path,
        method: req.method,
        headers: { ...req.headers, host: `127.0.0.1:${to.port}` },
      },
      (answer) => {
        res.writeHead(answer.statusCode, answer.headers);
        answer.pipe(res);
      },
    );
    onward.on("error", () => (res.headersSent ? res.destroy() : res.writeHead(502).end()));
    res.on("close", () => onward.destroy());
    req.pipe(onward);
  });
}
