import { test, expect } from '@playwright/test';

const DEMO_AUTH_STATE = JSON.stringify({
  state: {
    token: 'demo-token',
    user: { id: '1', email: 'demo@test.com', name: 'Demo User', role: 'admin', orgId: 'org-1' },
    organisation: null,
    activeEntity: null,
  },
  version: 0,
});

async function loginViaStorage(page: import('@playwright/test').Page) {
  await page.goto('/login');
  await page.evaluate((state) => {
    localStorage.setItem('ledgermind_token', 'demo-token');
    localStorage.setItem('ledgermind-auth', state);
  }, DEMO_AUTH_STATE);
}

test.describe('Navigation', () => {
  test('dashboard page renders after login', async ({ page }) => {
    await loginViaStorage(page);
    await page.goto('/dashboard');
    await expect(page.getByRole('heading', { name: /dashboard/i })).toBeVisible();
  });

  test('ledger page renders', async ({ page }) => {
    await loginViaStorage(page);
    await page.goto('/dashboard/ledger');
    // Page should load without error (heading or main content visible)
    await expect(page.locator('body')).not.toBeEmpty();
    await expect(page.locator('h1, h2').first()).toBeVisible();
  });

  test('invoices page renders', async ({ page }) => {
    await loginViaStorage(page);
    await page.goto('/dashboard/invoices');
    await expect(page.locator('body')).not.toBeEmpty();
    await expect(page.locator('h1, h2').first()).toBeVisible();
  });

  test('reports page renders', async ({ page }) => {
    await loginViaStorage(page);
    await page.goto('/dashboard/reports');
    await expect(page.locator('body')).not.toBeEmpty();
    await expect(page.locator('h1, h2').first()).toBeVisible();
  });

  test('mobile navigation reaches payroll within two taps', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await loginViaStorage(page);
    await page.goto('/dashboard');

    await page.getByRole('button', { name: /open navigation/i }).click();
    await page.getByRole('link', { name: /payroll/i }).click();

    await expect(page).toHaveURL(/\/dashboard\/payroll/);
    await expect(page.getByRole('heading', { name: /payroll/i })).toBeVisible();
  });
});
