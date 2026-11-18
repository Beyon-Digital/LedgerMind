import { describe, expect, it } from "vitest";

import { deploymentProblem, endpointProblem } from "./ProviderDialog";

describe("provider form rules mirror the server", () => {
  it("requires an endpoint for Azure but not for OpenAI or mock", () => {
    expect(endpointProblem("azure_openai", "")).toMatch(/enter the endpoint/i);
    expect(endpointProblem("openai", "")).toBeNull();
    expect(endpointProblem("mock", "")).toBeNull();
  });

  it("accepts https endpoints and http only for localhost", () => {
    expect(endpointProblem("azure_openai", "https://r.openai.azure.com/openai/v1")).toBeNull();
    expect(endpointProblem("openai", "http://localhost:11434/v1")).toBeNull();
    expect(endpointProblem("openai", "http://host.docker.internal:8080/v1")).toBeNull();
    expect(endpointProblem("openai", "http://example.com/v1")).toMatch(/https/);
  });

  it("rejects relative URLs, spaces and embedded credentials", () => {
    expect(endpointProblem("azure_openai", "my-resource.openai.azure.com")).toMatch(/absolute/i);
    expect(endpointProblem("azure_openai", "https://a b.example.com")).toMatch(/spaces/i);
    expect(endpointProblem("azure_openai", "https://user:pass@example.com")).toMatch(
      /credentials/i,
    );
    expect(endpointProblem("azure_openai", `https://e.com/${"a".repeat(500)}`)).toMatch(/500/);
  });

  it("requires a deployment name without spaces", () => {
    expect(deploymentProblem("")).toMatch(/enter the deployment/i);
    expect(deploymentProblem("gpt 4o")).toMatch(/spaces/i);
    expect(deploymentProblem("gpt-4o")).toBeNull();
  });
});
