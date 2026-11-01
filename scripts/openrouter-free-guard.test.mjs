import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, writeFile, chmod, rm, symlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Readable } from "node:stream";
import {
  MODEL,
  PROVIDER,
  CATALOG_URL,
  ENDPOINTS_URL,
  COMPLETIONS_URL,
  LOCAL_BEARER,
  GuardError,
  validatePricing,
  validatePublicMetadata,
  guardRequest,
  verifyPublicRoute,
  completeFree,
  createGuardHandler,
  readKeyFromDotenv,
} from "./openrouter-free-guard.mjs";

const metadata = () => {
  const entry = {
    id: MODEL,
    pricing: { prompt: "0", completion: "0" },
    architecture: {
      input_modalities: ["text", "image"],
      output_modalities: ["text"],
    },
    supported_parameters: ["tools", "structured_outputs"],
  };
  return [
    { data: [entry] },
    {
      data: {
        id: MODEL,
        endpoints: [
          {
            model_id: MODEL,
            tag: PROVIDER,
            status: 0,
            pricing: { prompt: "0", completion: "0", discount: 0 },
            supported_parameters: ["tools", "structured_outputs"],
          },
        ],
      },
    },
  ];
};
const request = () => ({
  model: MODEL,
  messages: [{ role: "user", content: "Synthetic: explain 12.0000 + 3.0000." }],
});
const json = (value, status = 200) =>
  new Response(JSON.stringify(value), {
    status,
    headers: { "content-type": "application/json" },
  });

test("pricing rejects absent, unknown, nonfinite, negative and tiny nonzero charges", () => {
  assert.equal(
    validatePricing({ prompt: "0", completion: 0, image: "0.0000" }),
    true,
  );
  for (const value of [
    undefined,
    null,
    {},
    { prompt: "0" },
    { prompt: "0", completion: "" },
    { prompt: "0", completion: "0", request: "0.01" },
    { prompt: "0", completion: "0", request: "1e-9999" },
    { prompt: "0", completion: "0", request: -1 },
    { prompt: "NaN", completion: "0" },
    { prompt: "0", completion: Infinity },
    { prompt: "0", completion: "0", overrides: [] },
  ]) {
    assert.equal(validatePricing(value), false);
  }
});

test("catalog and exact healthy provider endpoint must independently be zero cost and capable", () => {
  assert.deepEqual(validatePublicMetadata(...metadata()), {
    model: MODEL,
    provider: PROVIDER,
    prompt: "0",
    completion: "0",
  });
  const mutations = [
    ([catalog]) => {
      catalog.data[0].id = "paid/model";
    },
    ([catalog]) => {
      catalog.data[0].pricing.request = "0.01";
    },
    ([catalog]) => {
      catalog.data[0].supported_parameters = ["tools"];
    },
    ([, details]) => {
      details.data.endpoints[0].pricing.prompt = "0.000001";
    },
    ([, details]) => {
      details.data.endpoints[0].tag = "another-provider";
    },
    ([, details]) => {
      details.data.endpoints[0].status = 1;
    },
    ([, details]) => {
      details.data.id = "paid/model";
    },
    ([, details]) => {
      details.data.endpoints = [];
    },
  ];
  for (const mutate of mutations) {
    const values = metadata();
    mutate(values);
    assert.throws(
      () => validatePublicMetadata(...values),
      (error) =>
        error instanceof GuardError && error.code === "FREE_ROUTE_UNVERIFIED",
    );
  }
});

test("request enforces fixed model/provider/no fallback/zero ceilings and bounded text-only completion", () => {
  const result = guardRequest({
    ...request(),
    max_completion_tokens: 1024,
    tools: [
      {
        type: "function",
        function: { name: "read_accounts", parameters: { type: "object" } },
      },
    ],
  });
  assert.equal(result.max_tokens, 1024);
  assert.equal(result.max_completion_tokens, undefined);
  assert.equal(result.stream, false);
  assert.deepEqual(result.provider, {
    only: [PROVIDER],
    allow_fallbacks: false,
    require_parameters: true,
    max_price: { prompt: 0, completion: 0, request: 0, image: 0 },
  });
  for (const patch of [
    { model: "openrouter/free" },
    { model: "dots-studio/dots-3-note-preview" },
    { models: [MODEL, "paid/model"] },
    { provider: { allow_fallbacks: true } },
    { plugins: [{ id: "web" }] },
    { stream: true },
    { max_tokens: 4097 },
    { tools: [{ type: "web_search" }] },
    { tool_choice: { type: "web_search" } },
    {
      messages: [
        {
          role: "user",
          content: [
            {
              type: "image_url",
              image_url: { url: "https://example.invalid" },
            },
          ],
        },
      ],
    },
  ]) {
    assert.throws(() => guardRequest({ ...request(), ...patch }), GuardError);
  }
});

test("every completion checks fresh unauthenticated metadata before fixed TLS destination", async () => {
  const calls = [];
  const [catalog, details] = metadata();
  const fakeFetch = async (url, options) => {
    calls.push([url, options]);
    if (url === CATALOG_URL) return json(catalog);
    if (url === ENDPOINTS_URL) return json(details);
    if (url === COMPLETIONS_URL)
      return json({
        choices: [{ message: { content: "15.0000" } }],
        usage: { cost: 0 },
      });
    throw new Error("Unexpected URL");
  };
  for (let count = 0; count < 2; count++)
    await completeFree(request(), "synthetic-test-key", fakeFetch);
  assert.deepEqual(
    calls.map(([url]) => url),
    [
      CATALOG_URL,
      ENDPOINTS_URL,
      COMPLETIONS_URL,
      CATALOG_URL,
      ENDPOINTS_URL,
      COMPLETIONS_URL,
    ],
  );
  for (const [url, options] of calls) {
    assert.equal(options.redirect, "error");
    if (url !== COMPLETIONS_URL)
      assert.equal(options.headers.authorization, undefined);
    else {
      assert.equal(options.headers.authorization, "Bearer synthetic-test-key");
      assert.equal(JSON.parse(options.body).model, MODEL);
    }
  }
});

test("metadata failures stop before credential-bearing inference; no stale catalog or retry", async () => {
  const calls = [];
  await assert.rejects(
    () =>
      completeFree(request(), "synthetic-test-key", async (url) => {
        calls.push(url);
        return json({ error: "unavailable" }, 503);
      }),
    (error) => error.code === "FREE_ROUTE_UNVERIFIED",
  );
  assert.equal(calls.includes(COMPLETIONS_URL), false);
  await assert.rejects(
    () =>
      verifyPublicRoute(async () => {
        throw new Error("transport detail with synthetic secret");
      }),
    (error) => error.message === "FREE_ROUTE_UNVERIFIED",
  );
});

test("provider errors and nonzero usage never leak raw upstream error content", async () => {
  const [catalog, details] = metadata();
  for (const completion of [
    json({ error: "echoed synthetic credential" }, 429),
    json({ choices: [], usage: { cost: "0.01" } }),
    json({ error: "echoed synthetic credential", choices: [] }),
  ]) {
    await assert.rejects(
      () =>
        completeFree(request(), "synthetic-test-key", async (url) => {
          if (url === CATALOG_URL) return json(catalog);
          if (url === ENDPOINTS_URL) return json(details);
          return completion;
        }),
      (error) =>
        ["FREE_ROUTE_UNAVAILABLE", "ZERO_COST_NOT_CONFIRMED"].includes(
          error.code,
        ) && !error.message.includes("credential"),
    );
  }
});

test("HTTP handler rejects browser-origin, unauthorized, oversized, malformed and paid requests without network", async () => {
  const handler = createGuardHandler({
    key: "synthetic-test-key",
    fetchImpl: () => {
      throw new Error("must not fetch");
    },
  });
  for (const [headers, body, expected] of [
    [
      { authorization: `Bearer ${LOCAL_BEARER}`, origin: "http://localhost" },
      request(),
      403,
    ],
    [{ authorization: "Bearer wrong" }, request(), 403],
    [
      {
        authorization: `Bearer ${LOCAL_BEARER}`,
        "content-type": "application/json",
      },
      "bad json",
      400,
    ],
    [
      {
        authorization: `Bearer ${LOCAL_BEARER}`,
        "content-type": "application/json",
      },
      { ...request(), plugins: [] },
      400,
    ],
    [
      {
        authorization: `Bearer ${LOCAL_BEARER}`,
        "content-type": "application/json",
      },
      "a".repeat(1_048_577),
      413,
    ],
  ]) {
    const req = Readable.from([
      Buffer.from(typeof body === "string" ? body : JSON.stringify(body)),
    ]);
    Object.assign(req, {
      method: "POST",
      url: "/v1/chat/completions",
      headers,
    });
    let status;
    let output;
    await handler(req, {
      writeHead(code) {
        status = code;
      },
      end(value) {
        output = value;
      },
    });
    assert.equal(status, expected);
    assert.equal(output.includes("synthetic-test-key"), false);
  }
});

test("key parser reads only exact entry, refuses permissive/symlink/duplicate sources, and emits static errors", async () => {
  const directory = await mkdtemp(join(tmpdir(), "ledgermind-guard-test-"));
  try {
    const filename = join(directory, ".env");
    await writeFile(
      filename,
      "OTHER_SECRET=do-not-export\nOPENROUTER_API_KEY='synthetic-key-only-0000000000'\n",
      { mode: 0o600 },
    );
    assert.equal(
      await readKeyFromDotenv(filename),
      "synthetic-key-only-0000000000",
    );
    assert.equal(process.env.OTHER_SECRET, undefined);
    await chmod(filename, 0o644);
    await assert.rejects(
      () => readKeyFromDotenv(filename),
      (error) => error.message === "KEY_SOURCE_UNAVAILABLE",
    );
    await chmod(filename, 0o600);
    const linked = join(directory, "link.env");
    await symlink(filename, linked);
    await assert.rejects(() => readKeyFromDotenv(linked), GuardError);
    await writeFile(
      filename,
      "OPENROUTER_API_KEY=synthetic-key-only-0000000000\nOPENROUTER_API_KEY=synthetic-key-only-1111111111\n",
    );
    await assert.rejects(
      () => readKeyFromDotenv(filename),
      (error) => error.message === "KEY_SOURCE_UNAVAILABLE",
    );
  } finally {
    await rm(directory, { recursive: true });
  }
});
