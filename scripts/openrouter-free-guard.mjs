#!/usr/bin/env node
/** Temporary, loopback-only inference guard. No credential is read on import. */
import { createServer } from "node:http";
import { constants } from "node:fs";
import { open } from "node:fs/promises";
import { createInterface } from "node:readline";
import { isAbsolute } from "node:path";
import { pathToFileURL } from "node:url";

export const MODEL = "dots-studio/dots-3-note-preview:free";
export const PROVIDER = "atlas-cloud/fp8";
export const CATALOG_URL = "https://openrouter.ai/api/v1/models";
export const ENDPOINTS_URL = `${CATALOG_URL}/${MODEL}/endpoints`;
export const COMPLETIONS_URL = "https://openrouter.ai/api/v1/chat/completions";
export const LOCAL_BEARER = "ledgermind-free-test";
const MAX_BODY = 1_048_576;
const MAX_RESPONSE = 8_388_608;
const REQUIRED_PARAMETERS = ["tools", "structured_outputs"];

export class GuardError extends Error {
  constructor(status, code) {
    super(code);
    this.status = status;
    this.code = code;
  }
}

function reject(status, code) {
  throw new GuardError(status, code);
}

function zeroPrice(value) {
  if (typeof value !== "string" && typeof value !== "number") return false;
  if (
    typeof value === "string" &&
    !/^[-+]?(?:0+(?:\.0*)?|\.0+)(?:e[-+]?\d+)?$/i.test(value)
  )
    return false;
  return Number.isFinite(Number(value)) && Number(value) === 0;
}

export function validatePricing(pricing) {
  return (
    pricing !== null &&
    typeof pricing === "object" &&
    !Array.isArray(pricing) &&
    Object.hasOwn(pricing, "prompt") &&
    Object.hasOwn(pricing, "completion") &&
    Object.values(pricing).every(zeroPrice)
  );
}

function supportsRequired(entry) {
  return (
    Array.isArray(entry?.supported_parameters) &&
    REQUIRED_PARAMETERS.every((name) =>
      entry.supported_parameters.includes(name),
    )
  );
}

export function validatePublicMetadata(catalog, details) {
  const model = Array.isArray(catalog?.data)
    ? catalog.data.find((entry) => entry?.id === MODEL)
    : undefined;
  const endpointData = details?.data;
  const endpoint = Array.isArray(endpointData?.endpoints)
    ? endpointData.endpoints.find((entry) => entry?.tag === PROVIDER)
    : undefined;
  if (
    !model ||
    !validatePricing(model.pricing) ||
    !supportsRequired(model) ||
    !model.architecture?.input_modalities?.includes("text") ||
    !model.architecture?.output_modalities?.includes("text") ||
    endpointData?.id !== MODEL ||
    !endpoint ||
    endpoint.model_id !== MODEL ||
    endpoint.status !== 0 ||
    !validatePricing(endpoint.pricing) ||
    !supportsRequired(endpoint)
  ) {
    reject(503, "FREE_ROUTE_UNVERIFIED");
  }
  return { model: MODEL, provider: PROVIDER, prompt: "0", completion: "0" };
}

async function boundedJson(response, limit = MAX_RESPONSE) {
  if (!response.ok || !response.body) reject(503, "UPSTREAM_UNAVAILABLE");
  const reader = response.body.getReader();
  const chunks = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > limit) {
        await reader.cancel();
        reject(503, "UPSTREAM_UNAVAILABLE");
      }
      chunks.push(Buffer.from(value));
    }
    return JSON.parse(Buffer.concat(chunks).toString("utf8"));
  } catch (error) {
    if (error instanceof GuardError) throw error;
    reject(503, "UPSTREAM_UNAVAILABLE");
  }
}

export async function verifyPublicRoute(fetchImpl = fetch) {
  try {
    const responses = await Promise.all(
      [CATALOG_URL, ENDPOINTS_URL].map((url) =>
        fetchImpl(url, {
          redirect: "error",
          signal: AbortSignal.timeout(20_000),
          headers: { accept: "application/json" },
        }),
      ),
    );
    const [catalog, details] = await Promise.all(
      responses.map((response) => boundedJson(response)),
    );
    return validatePublicMetadata(catalog, details);
  } catch {
    reject(503, "FREE_ROUTE_UNVERIFIED");
  }
}

const ALLOWED_FIELDS = new Set([
  "model",
  "messages",
  "max_tokens",
  "max_completion_tokens",
  "temperature",
  "top_p",
  "stop",
  "stream",
  "tools",
  "tool_choice",
  "response_format",
  "reasoning",
  "include_reasoning",
  "seed",
  "frequency_penalty",
  "presence_penalty",
  "parallel_tool_calls",
]);

export function guardRequest(input) {
  if (
    !input ||
    typeof input !== "object" ||
    Array.isArray(input) ||
    input.model !== MODEL ||
    !Array.isArray(input.messages) ||
    input.messages.length === 0 ||
    Object.keys(input).some((field) => !ALLOWED_FIELDS.has(field))
  ) {
    reject(400, "REQUEST_NOT_ALLOWED");
  }
  if (input.stream === true) reject(400, "STREAMING_NOT_ENABLED");
  if (
    input.tools !== undefined &&
    (!Array.isArray(input.tools) ||
      input.tools.some(
        (tool) =>
          tool?.type !== "function" ||
          !tool.function ||
          typeof tool.function.name !== "string",
      ))
  ) {
    reject(400, "FUNCTION_TOOLS_REQUIRED");
  }
  if (
    typeof input.tool_choice === "object" &&
    input.tool_choice !== null &&
    input.tool_choice.type !== "function"
  )
    reject(400, "FUNCTION_TOOLS_REQUIRED");
  // Only synthetic text and normal tool results are accepted. Remote media URLs,
  // file processing, plugins and image/audio generation cannot reach a provider.
  if (
    input.messages.some(
      (message) =>
        !message ||
        typeof message !== "object" ||
        !["system", "user", "assistant", "tool"].includes(message.role) ||
        (message.content !== null && typeof message.content !== "string"),
    )
  ) {
    reject(400, "TEXT_MESSAGES_REQUIRED");
  }
  const requestedLimit =
    input.max_completion_tokens ?? input.max_tokens ?? 4096;
  if (
    !Number.isSafeInteger(requestedLimit) ||
    requestedLimit < 1 ||
    requestedLimit > 4096
  ) {
    reject(400, "TOKEN_LIMIT_NOT_ALLOWED");
  }
  const { max_completion_tokens: _discard, ...body } = input;
  return {
    ...body,
    model: MODEL,
    max_tokens: requestedLimit,
    stream: false,
    provider: {
      only: [PROVIDER],
      allow_fallbacks: false,
      require_parameters: true,
      max_price: { prompt: 0, completion: 0, request: 0, image: 0 },
    },
  };
}

export async function completeFree(input, key, fetchImpl = fetch) {
  const body = guardRequest(input);
  await verifyPublicRoute(fetchImpl);
  let response;
  try {
    response = await fetchImpl(COMPLETIONS_URL, {
      method: "POST",
      redirect: "error",
      signal: AbortSignal.timeout(90_000),
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${key}`,
      },
      body: JSON.stringify(body),
    });
  } catch {
    reject(503, "FREE_ROUTE_UNAVAILABLE");
  }
  // Never return a provider's error body, which may contain echoed credentials.
  if (!response.ok) reject(503, "FREE_ROUTE_UNAVAILABLE");
  const result = await boundedJson(response);
  if (!Array.isArray(result?.choices) || result.error)
    reject(503, "FREE_ROUTE_UNAVAILABLE");
  if (
    result.usage &&
    Object.hasOwn(result.usage, "cost") &&
    !zeroPrice(result.usage.cost)
  ) {
    reject(503, "ZERO_COST_NOT_CONFIRMED");
  }
  return result;
}

/** Only --serve calls this function. It never exports or logs any env value. */
export async function readKeyFromDotenv(filename) {
  if (!isAbsolute(filename)) reject(500, "KEY_SOURCE_UNAVAILABLE");
  let source;
  let handle;
  try {
    // O_NOFOLLOW and fstat bind the permissions check to the file descriptor;
    // changing the path after verification cannot swap in a different source.
    handle = await open(filename, constants.O_RDONLY | constants.O_NOFOLLOW);
    const info = await handle.stat();
    if (
      !info.isFile() ||
      (info.mode & 0o077) !== 0 ||
      (process.getuid && info.uid !== process.getuid()) ||
      info.size > MAX_BODY
    ) {
      reject(500, "KEY_SOURCE_UNAVAILABLE");
    }
    source = createInterface({
      input: handle.createReadStream({ autoClose: false }),
      crlfDelay: Infinity,
    });
    let key;
    for await (const line of source) {
      const match = line.match(
        /^\s*(?:export\s+)?OPENROUTER_API_KEY\s*=\s*(.*?)\s*$/,
      );
      if (!match) continue;
      if (key !== undefined) reject(500, "KEY_SOURCE_UNAVAILABLE");
      let value = match[1];
      if (
        (value.startsWith('"') && value.endsWith('"')) ||
        (value.startsWith("'") && value.endsWith("'"))
      )
        value = value.slice(1, -1);
      if (!/^[A-Za-z0-9_.:-]{20,512}$/.test(value))
        reject(500, "KEY_SOURCE_UNAVAILABLE");
      key = value;
    }
    if (!key) reject(500, "KEY_SOURCE_UNAVAILABLE");
    return key;
  } catch {
    reject(500, "KEY_SOURCE_UNAVAILABLE");
  } finally {
    source?.close();
    await handle?.close();
  }
}

function sendJson(response, status, data) {
  response.writeHead(status, {
    "content-type": "application/json",
    "cache-control": "no-store",
  });
  response.end(JSON.stringify(data));
}

export function createGuardHandler({ key, fetchImpl = fetch }) {
  return async (request, response) => {
    try {
      if (
        request.headers.origin ||
        request.headers.authorization !== `Bearer ${LOCAL_BEARER}`
      ) {
        reject(403, "LOCAL_CLIENT_REQUIRED");
      }
      if (request.method === "GET" && request.url === "/health") {
        return sendJson(response, 200, {
          status: "ok",
          model: MODEL,
          mode: "free-only",
        });
      }
      if (
        request.method !== "POST" ||
        !["/v1/chat/completions", "/chat/completions"].includes(request.url)
      ) {
        reject(404, "ROUTE_NOT_ALLOWED");
      }
      if (!request.headers["content-type"]?.startsWith("application/json"))
        reject(415, "JSON_REQUIRED");
      const chunks = [];
      let size = 0;
      for await (const chunk of request) {
        size += chunk.length;
        if (size > MAX_BODY) reject(413, "REQUEST_TOO_LARGE");
        chunks.push(chunk);
      }
      let input;
      try {
        input = JSON.parse(Buffer.concat(chunks).toString("utf8"));
      } catch {
        reject(400, "INVALID_JSON");
      }
      const result = await completeFree(input, key, fetchImpl);
      sendJson(response, 200, result);
    } catch (error) {
      const safe =
        error instanceof GuardError
          ? error
          : new GuardError(503, "FREE_ROUTE_UNAVAILABLE");
      sendJson(response, safe.status, {
        error: {
          code: safe.code,
          message:
            "The verified free model is unavailable. No fallback was used.",
        },
      });
    }
  };
}

export async function main(args = process.argv.slice(2)) {
  if (args.length === 1 && args[0] === "--verify-public") {
    console.log(JSON.stringify(await verifyPublicRoute()));
    return;
  }
  if (
    args.length === 3 &&
    args[0] === "--serve" &&
    args[1] === "--key-source"
  ) {
    await verifyPublicRoute();
    const key = await readKeyFromDotenv(args[2]);
    const server = createServer(createGuardHandler({ key }));
    server.requestTimeout = 120_000;
    server.headersTimeout = 10_000;
    await new Promise((resolve, rejectListen) => {
      server.once("error", rejectListen);
      server.listen(8879, "127.0.0.1", resolve);
    });
    console.log(
      "Free-only guard listening on 127.0.0.1:8879; no credential persisted.",
    );
    const stop = () => server.close(() => process.exit(0));
    process.once("SIGINT", stop);
    process.once("SIGTERM", stop);
    return;
  }
  console.log(
    "Usage: node scripts/openrouter-free-guard.mjs --verify-public\nAfter explicit reuse approval: --serve --key-source /absolute/owner-only/.env",
  );
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  main().catch(() => {
    console.error(
      "Free-only guard stopped: verified route or protected key source unavailable.",
    );
    process.exitCode = 1;
  });
}
