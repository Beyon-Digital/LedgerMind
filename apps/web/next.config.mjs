/** @type {import("next").NextConfig} */
const nextConfig = {
  reactStrictMode: true,
  // @finops/ui ships TypeScript source (its `main` points at src/index.ts), so
  // Next must transpile it as part of the app build rather than expecting a
  // pre-compiled dist bundle.
  transpilePackages: ["@finops/ui"],
};

export default nextConfig;
