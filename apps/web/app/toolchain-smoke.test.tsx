import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { render } from "@testing-library/react";
import Decimal from "decimal.js";
import * as urql from "urql";
import { describe, expect, it } from "vitest";

import { DashboardLayout } from "@/components/dashboard-layout";

/**
 * SMOKE test for the web toolchain and shell mount (task 1.2).
 *
 * Confirms the foundations the rest of the spec builds on are in place:
 *   1. The `urql` GraphQL client and `decimal.js` exact-decimal engine import
 *      cleanly (the typed client + Decimal_Engine dependencies from task 1.1).
 *   2. The reused scaffold `DashboardLayout` renders the fixed 240px sidebar
 *      and a fluid main content region (Requirement 15.3).
 *   3. `apps/web` is a pure frontend — it contributes no backend, resolver, or
 *      database-migration code (Non-Goals: resolvers/RBAC/SAS/fan-out and
 *      schema/migrations are owned by other specs).
 */

// apps/web root — vitest runs with its working directory at the package root.
const WEB_ROOT = process.cwd();

describe("toolchain imports cleanly", () => {
  it("imports urql with its client + Provider surface", () => {
    // urql is the typed GraphQL_Client library (Requirement 1 / task 4.x).
    expect(typeof urql.createClient).toBe("function");
    expect(urql.Provider).toBeDefined();
    expect(urql.fetchExchange).toBeDefined();
  });

  it("imports decimal.js and performs exact-decimal arithmetic", () => {
    // The Decimal_Engine must never round through binary float (Requirement 2).
    // 0.1 + 0.2 is the canonical IEEE-754 failure; decimal.js gets it exact.
    expect(new Decimal("0.1").plus("0.2").toString()).toBe("0.3");
    expect(new Decimal("1200.0000").equals("1200")).toBe(true);
  });
});

describe("reused DashboardLayout shell mounts (Requirement 15.3)", () => {
  it("renders a fixed 240px sidebar and a fluid main region", () => {
    const { container } = render(
      <DashboardLayout>
        <div data-testid="page-body">ledger</div>
      </DashboardLayout>,
    );

    const aside = container.querySelector("aside");
    const main = container.querySelector("main");

    // w-60 == Tailwind's fixed 240px sidebar width token (60 * 4px).
    expect(aside).not.toBeNull();
    expect(aside).toHaveClass("w-60");

    // The main region is offset by the sidebar width (ml-60) and otherwise
    // fluid — it has no fixed width, so it reflows to fill the remaining space.
    expect(main).not.toBeNull();
    expect(main).toHaveClass("ml-60");
    expect(main?.className).not.toMatch(/\bw-\d/);

    // Page content lands in the main region, not the sidebar.
    const body = container.querySelector('[data-testid="page-body"]');
    expect(main?.contains(body)).toBe(true);
    expect(aside?.contains(body)).toBe(false);
  });
});

describe("apps/web contributes no backend/migration code", () => {
  it("declares no backend, server, or database/migration dependencies", () => {
    const pkg = JSON.parse(
      readFileSync(join(WEB_ROOT, "package.json"), "utf8"),
    ) as {
      dependencies?: Record<string, string>;
      devDependencies?: Record<string, string>;
    };

    const allDeps = Object.keys({
      ...pkg.dependencies,
      ...pkg.devDependencies,
    });

    // Backend frameworks, DB drivers/ORMs, and migration tooling have no place
    // in the frontend app — those contracts are owned by specs 1–3.
    const FORBIDDEN = [
      "express",
      "fastify",
      "koa",
      "@nestjs/core",
      "pg",
      "mysql",
      "mysql2",
      "sqlite3",
      "better-sqlite3",
      "mongodb",
      "mongoose",
      "redis",
      "ioredis",
      "prisma",
      "@prisma/client",
      "typeorm",
      "sequelize",
      "drizzle-orm",
      "knex",
      "node-pg-migrate",
      "@graphql-tools/schema",
      "apollo-server",
      "@apollo/server",
      "graphql-yoga",
    ];

    const offenders = allDeps.filter((dep) => FORBIDDEN.includes(dep));
    expect(offenders).toEqual([]);
  });

  it("ships no migrations, resolver, or server source directories", () => {
    const topLevel = readdirSync(WEB_ROOT, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => entry.name);

    const BACKEND_DIRS = [
      "migrations",
      "migration",
      "resolvers",
      "server",
      "prisma",
      "alembic",
      "db",
    ];

    const offenders = topLevel.filter((name) => BACKEND_DIRS.includes(name));
    expect(offenders).toEqual([]);
  });
});
