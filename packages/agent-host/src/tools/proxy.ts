// The agent browser's only way out. Every request it makes (pages, redirects,
// subresources, sockets) passes here, where the name is resolved and refused if
// any address is on this computer or network, and the connection goes to the
// address that was checked. A public name pointing at 127.0.0.1 therefore gets
// nowhere.

import { lookup } from "node:dns/promises";
import { createServer, request as httpRequest, type IncomingMessage } from "node:http";
import { connect, isIP, type Socket } from "node:net";
import { isPublicAddress } from "../policy/urls.ts";

export type Resolve = (host: string) => Promise<string[]>;

const systemResolve: Resolve = async (host) =>
  (await lookup(host, { all: true, verbatim: true })).map((entry) => entry.address);

export interface GuardOptions {
  resolve?: Resolve;
  /** Which resolved addresses may be reached. Tests loosen this. */
  allow?: (address: string) => boolean;
}

export interface Guard {
  url: string;
  close(): Promise<void>;
}

export async function startGuardProxy(options: GuardOptions = {}): Promise<Guard> {
  const resolve = options.resolve ?? systemResolve;
  const allow = options.allow ?? isPublicAddress;
  const sockets = new Set<Socket>();

  const target = async (hostname: string): Promise<string> => {
    const host = hostname.replace(/^\[|\]$/g, "");
    const addresses = isIP(host) ? [host] : await resolve(host);
    if (addresses.length === 0 || !addresses.every(allow)) throw new Error("refused");
    return addresses[0]!;
  };

  const server = createServer((incoming, response) => {
    void (async () => {
      const url = new URL(incoming.url ?? "");
      if (url.protocol !== "http:") throw new Error("refused");
      const address = await target(url.hostname);
      const headers: IncomingMessage["headers"] = { ...incoming.headers, host: url.host };
      delete headers["proxy-connection"];
      delete headers["proxy-authorization"];
      const upstream = httpRequest(
        {
          host: address,
          port: url.port || 80,
          method: incoming.method,
          path: `${url.pathname}${url.search}`,
          headers,
        },
        (reply) => {
          response.writeHead(reply.statusCode ?? 502, reply.headers);
          reply.pipe(response);
        },
      );
      upstream.on("error", () => response.destroy());
      incoming.pipe(upstream);
    })().catch(() => {
      response.writeHead(403, { "content-type": "text/plain" });
      response.end("LedgerMind does not let the agent open this address.");
    });
  });

  // https and websockets arrive as tunnels.
  server.on("connect", (incoming: IncomingMessage, client: Socket, head: Buffer) => {
    client.on("error", () => undefined);
    void (async () => {
      const url = new URL(`http://${incoming.url}`);
      const address = await target(url.hostname);
      const upstream = connect(Number(url.port || 443), address, () => {
        client.write("HTTP/1.1 200 Connection Established\r\n\r\n");
        upstream.write(head);
        upstream.pipe(client);
        client.pipe(upstream);
      });
      sockets.add(upstream);
      upstream.on("error", () => client.destroy());
      upstream.on("close", () => {
        sockets.delete(upstream);
        client.destroy();
      });
      client.on("close", () => upstream.destroy());
    })().catch(() => client.end("HTTP/1.1 403 Forbidden\r\n\r\n"));
  });

  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
  });

  await new Promise<void>((done, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", done);
  });
  server.unref();
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("The browser guard did not start.");
  return {
    url: `http://127.0.0.1:${address.port}`,
    close: () =>
      new Promise((done) => {
        for (const socket of sockets) socket.destroy();
        server.close(() => done());
      }),
  };
}
