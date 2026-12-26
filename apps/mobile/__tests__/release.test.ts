//! What a release build would carry: settings that are complete, pictures that
//! exist, and store text that fits and claims only what the app does.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { releaseProblems } from "../scripts/check-release-config.cjs";

const root = join(__dirname, "..");
const json = (file: string) =>
  JSON.parse(readFileSync(join(root, file), "utf8"));
const app = json("app.json");
const eas = json("eas.json");
const listing = readFileSync(
  join(root, "../../docs/mobile/store-listing.md"),
  "utf8",
);

/** A text without its comments, an unclosed one included. */
const withoutComments = (text: string): string =>
  text
    .split("<!--")
    .map((part, at) =>
      at === 0 ? part : part.split("-->").slice(1).join("-->"),
    )
    .join("");

/** The text under a heading, without its comments. */
const section = (name: string): string => {
  const found = new RegExp(
    `^## ${name}\\n([\\s\\S]*?)(?=^## |$(?![\\s\\S]))`,
    "m",
  ).exec(listing)?.[1];
  const body = withoutComments(found ?? "").trim();
  if (!body) throw new Error(`No "${name}" in the store listing.`);
  return body;
};

describe("the release settings", () => {
  const filled = {
    app: {
      expo: {
        ...app.expo,
        owner: "beyond",
        updates: { url: "https://u.expo.dev/1" },
        extra: { eas: { projectId: "1" } },
      },
    },
    eas: {
      build: {
        production: {
          env: {
            EXPO_PUBLIC_API_BASE_URL: "https://api.test",
            EXPO_PUBLIC_WEB_URL: "https://app.test",
            EXPO_PUBLIC_AUTH_ISSUER_URL: "https://auth.test",
            EXPO_PUBLIC_AUTH_CLIENT_ID: "mobile",
            EXPO_PUBLIC_AUTH_AUDIENCE: "books",
          },
        },
      },
    },
  };

  it("stop a build while a placeholder is left, and say which", () => {
    const problems = releaseProblems("production", { app, eas });
    const placeholders = JSON.stringify([app, eas.build.production]).match(
      /REPLACE_WITH/g,
    );
    expect(problems.length).toBe(placeholders?.length ?? 0);
  });

  it("pass once they are filled in", () => {
    expect(releaseProblems("production", filled)).toEqual([]);
  });

  it("refuse an address that is not https, and an unknown profile", () => {
    expect(
      releaseProblems("production", {
        ...filled,
        env: { EXPO_PUBLIC_API_BASE_URL: "http://localhost:8101" },
      }),
    ).toEqual(["EXPO_PUBLIC_API_BASE_URL must be an https address."]);
    expect(releaseProblems("nope", filled)).toHaveLength(1);
  });

  it("let a development build run against this computer", () => {
    expect(releaseProblems("development", { app, eas })).toEqual([]);
  });
});

describe("the app's pictures and permissions", () => {
  it("names an icon and splash that exist, the icon square and opaque", () => {
    const splash = app.expo.plugins.find(
      (plugin: unknown) =>
        Array.isArray(plugin) && plugin[0] === "expo-splash-screen",
    )[1];
    for (const file of [
      app.expo.icon,
      app.expo.android.adaptiveIcon.foregroundImage,
      app.expo.android.adaptiveIcon.monochromeImage,
      splash.image,
    ])
      expect(existsSync(join(root, file))).toBe(true);
    const png = readFileSync(join(root, app.expo.icon));
    expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([1024, 1024]);
    // PNG colour type 2 has no alpha channel; the App Store refuses one.
    expect(png[25]).toBe(2);
  });

  it("asks for no permission the app does not use", () => {
    expect(app.expo.android.blockedPermissions).toEqual(
      expect.arrayContaining([
        "android.permission.READ_MEDIA_IMAGES",
        "android.permission.SYSTEM_ALERT_WINDOW",
      ]),
    );
  });

  it("declares its data without tracking", () => {
    const manifest = app.expo.ios.privacyManifests;
    expect(manifest.NSPrivacyTracking).toBe(false);
    for (const type of manifest.NSPrivacyCollectedDataTypes)
      expect(type.NSPrivacyCollectedDataTypeTracking).toBe(false);
  });
});

describe("the store text", () => {
  it.each([
    ["Name", 30],
    ["Subtitle", 30],
    ["Short description", 80],
    ["Promotional text", 170],
    ["Keywords", 100],
    ["Description", 4000],
  ])("%s fits in %i characters", (name, limit) => {
    expect(section(name).length).toBeLessThanOrEqual(limit);
  });

  it("says plainly that nothing is filed and no bank is connected", () => {
    const description = section("Description");
    expect(description).toMatch(/does not file returns/);
    expect(description).toMatch(/does not connect to your bank/);
    const rest = description.replace(/[^.]*\bdoes not\b[^.]*\./g, "");
    expect(rest).not.toMatch(
      /\bfiles? (your|returns)|bank feed|bank connection|offline|certified/i,
    );
  });
});
