jest.mock("expo-constants", () => ({
  expoConfig: {
    extra: {
      apiBaseUrl: "https://extra.example",
      authIssuerUrl: "https://extra-identity.example",
      authClientId: "extra-client",
      authAudience: "extra-audience",
    },
  },
}));

const names = [
  "EXPO_PUBLIC_API_BASE_URL",
  "EXPO_PUBLIC_AUTH_ISSUER_URL",
  "EXPO_PUBLIC_AUTH_CLIENT_ID",
  "EXPO_PUBLIC_AUTH_AUDIENCE",
] as const;
const original = Object.fromEntries(
  names.map((name) => [name, process.env[name]]),
);
afterEach(() => {
  for (const name of names) {
    if (original[name] === undefined) delete process.env[name];
    else process.env[name] = original[name];
  }
  jest.resetModules();
});

it("honors Expo's statically referenced public configuration overrides", () => {
  process.env.EXPO_PUBLIC_API_BASE_URL = "https://api.example";
  process.env.EXPO_PUBLIC_AUTH_ISSUER_URL = "https://identity.example";
  process.env.EXPO_PUBLIC_AUTH_CLIENT_ID = "native-client";
  process.env.EXPO_PUBLIC_AUTH_AUDIENCE = "native-resource";
  const { runtimeConfig, authConfigured } =
    jest.requireActual<typeof import("../src/lib/config")>("../src/lib/config");
  expect(runtimeConfig()).toEqual({
    apiBaseUrl: "https://api.example",
    authIssuerUrl: "https://identity.example",
    authClientId: "native-client",
    authAudience: "native-resource",
  });
  expect(authConfigured()).toBe(true);
});

it("uses app extra for absent or empty public values", () => {
  for (const name of names) process.env[name] = "";
  const { runtimeConfig } =
    jest.requireActual<typeof import("../src/lib/config")>("../src/lib/config");
  expect(runtimeConfig()).toEqual({
    apiBaseUrl: "https://extra.example",
    authIssuerUrl: "https://extra-identity.example",
    authClientId: "extra-client",
    authAudience: "extra-audience",
  });
});
