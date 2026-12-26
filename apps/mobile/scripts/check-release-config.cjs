// Stops a preview or production build that would not work: a setting still
// holding its placeholder, or an address that is not https. EAS runs it first
// (`eas-build-pre-install`); by hand:
//   node apps/mobile/scripts/check-release-config.cjs production
const { readFileSync } = require("node:fs");
const { join } = require("node:path");

const PLACEHOLDER = /REPLACE_WITH_[A-Z_]+/;
const REQUIRED = [
  "EXPO_PUBLIC_API_BASE_URL",
  "EXPO_PUBLIC_WEB_URL",
  "EXPO_PUBLIC_AUTH_ISSUER_URL",
  "EXPO_PUBLIC_AUTH_CLIENT_ID",
  "EXPO_PUBLIC_AUTH_AUDIENCE",
];
const ADDRESSES = REQUIRED.filter((name) => name.endsWith("_URL"));

/** Every reason the profile cannot be built, in words; empty when it can.
 * `env` is what the build machine sets, which wins over `eas.json`. */
function releaseProblems(profile, { app, eas, env = {} }) {
  // A development build runs against this computer and needs no account.
  if (profile === "development") return [];
  const build = eas.build[profile];
  if (!build) return [`eas.json has no "${profile}" profile.`];
  const problems = [];
  const settings = { ...build.env, ...env };
  for (const name of REQUIRED) {
    const value = settings[name];
    if (!value) problems.push(`${name} is not set.`);
    else if (PLACEHOLDER.test(value))
      problems.push(`${name} is still a placeholder.`);
    else if (ADDRESSES.includes(name) && !value.startsWith("https://"))
      problems.push(`${name} must be an https address.`);
  }
  const expo = app.expo;
  for (const [name, value] of [
    ["owner", expo.owner],
    ["updates.url", expo.updates?.url],
    ["extra.eas.projectId", expo.extra?.eas?.projectId],
  ])
    if (!value || PLACEHOLDER.test(value))
      problems.push(`app.json ${name} is not filled in.`);
  return problems;
}

module.exports = { releaseProblems };

if (require.main === module) {
  const root = join(__dirname, "..");
  const load = (file) => JSON.parse(readFileSync(join(root, file), "utf8"));
  const profile = process.env.EAS_BUILD_PROFILE ?? process.argv[2];
  if (!profile) {
    console.error("Name a build profile: preview or production.");
    process.exit(1);
  }
  const problems = releaseProblems(profile, {
    app: load("app.json"),
    eas: load("eas.json"),
    env: process.env.EAS_BUILD_PROFILE ? process.env : {},
  });
  if (problems.length > 0) {
    console.error(`The ${profile} build cannot be made yet:`);
    for (const problem of problems) console.error(`- ${problem}`);
    process.exit(1);
  }
  console.log(`The ${profile} settings are complete.`);
}
