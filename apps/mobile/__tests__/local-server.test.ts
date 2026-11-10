import { normalizeLocalServerUrl } from "../src/lib/local-server";

it.each([
  "http://192.168.1.10:8482",
  "http://10.0.0.2:8482",
  "http://172.16.0.2:8482",
  "http://127.0.0.1:8482",
  "http://localhost:8482",
  "https://my-mac.local:8482",
  "http://[::1]:8482",
  "http://[fd00::2]:8482",
  "http://[fe80::2]:8482",
])("accepts a local origin: %s", (server) => {
  expect(normalizeLocalServerUrl(` ${server}/ `)).toBe(server);
});

it.each([
  "https://example.com",
  "http://8.8.8.8:8482",
  "http://172.32.0.1:8482",
  "file:///tmp/server",
  "192.168.1.10:8482",
  "http://name:secret@192.168.1.10:8482",
  "http://192.168.1.10:8482/api",
  "http://192.168.1.10:8482?code=secret",
  "http://192.168.1.10:8482#secret",
  "http://192.168.1.10\\@evil.example",
])("rejects a non-local or non-origin address", (server) => {
  expect(() => normalizeLocalServerUrl(server)).toThrow("local server address");
});
