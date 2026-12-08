import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer, request } from "node:http";
import { connect } from "node:net";
import test from "node:test";
import { startGuardProxy } from "../src/tools/proxy.ts";

async function origin() {
  const server = createServer((req, res) => res.end(`hello ${req.headers.host}`));
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address() as { port: number };
  return { port, close: () => server.close() };
}

function get(proxy: string, url: string) {
  const { hostname, port } = new URL(proxy);
  return new Promise<{ status: number; body: string }>((done, reject) => {
    request({ host: hostname, port, path: url, method: "GET" }, (response) => {
      let body = "";
      response.on("data", (chunk) => (body += chunk));
      response.on("end", () => done({ status: response.statusCode ?? 0, body }));
    })
      .on("error", reject)
      .end();
  });
}

function tunnel(proxy: string, authority: string) {
  const { port } = new URL(proxy);
  return new Promise<string>((done, reject) => {
    const socket = connect(Number(port), "127.0.0.1", () =>
      socket.write(`CONNECT ${authority} HTTP/1.1\r\nHost: ${authority}\r\n\r\n`),
    );
    socket.once("data", (chunk) => {
      socket.destroy();
      done(chunk.toString().split("\r\n")[0]!);
    });
    socket.on("error", reject);
  });
}

test("names that resolve to this computer or network are refused", async (t) => {
  const site = await origin();
  const guard = await startGuardProxy({
    resolve: async (host) =>
      host === "mixed.example" ? ["93.184.216.34", "127.0.0.1"] : ["127.0.0.1"],
  });
  t.after(async () => {
    await guard.close();
    site.close();
  });
  for (const url of [
    `http://rebind.example:${site.port}/`,
    `http://mixed.example:${site.port}/`,
    `http://127.0.0.1:${site.port}/`,
    `http://localhost:${site.port}/`,
    "http://[::1]:9/",
    "http://169.254.169.254/latest",
  ]) {
    assert.equal((await get(guard.url, url)).status, 403, url);
  }
  for (const authority of [`rebind.example:${site.port}`, `127.0.0.1:${site.port}`]) {
    assert.match(await tunnel(guard.url, authority), /403/, authority);
  }
});

test("an allowed address is reached at the address that was checked", async (t) => {
  const site = await origin();
  const guard = await startGuardProxy({ resolve: async () => ["127.0.0.1"], allow: () => true });
  t.after(async () => {
    await guard.close();
    site.close();
  });
  const reply = await get(guard.url, `http://books.example:${site.port}/x`);
  assert.deepEqual(reply, { status: 200, body: `hello books.example:${site.port}` });
  assert.match(await tunnel(guard.url, `books.example:${site.port}`), /200/);
});
