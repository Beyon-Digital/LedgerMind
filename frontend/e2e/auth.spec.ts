import { test, expect } from '@playwright/test';

test.describe('Authentication', () => {
  test('navigating to / redirects to /dashboard', async ({ page }) => {
    // Pre-set a token so the app doesn't redirect to login
    await page.goto('/login');
    await page.evaluate(() => {
      localStorage.setItem('ledgermind_token', 'demo-token');
      localStorage.setItem(
        'ledgermind-auth',
        JSON.stringify({ state: { token: 'demo-token', user: { id: '1', email: 'demo@test.com', name: 'Demo', role: 'admin', orgId: 'org-1' } }, version: 0 }),
      );
    });
    await page.goto('/');
    await expect(page).toHaveURL(/\/dashboard/);
  });

  test('login page shows email and password fields', async ({ page }) => {
    await page.goto('/login');
    await expect(page.locator('input[type="email"]')).toBeVisible();
    await expect(page.locator('input[type="password"]')).toBeVisible();
  });

  test('submitting the login form navigates to dashboard', async ({ page }) => {
    await page.goto('/login');
    await page.locator('input[type="email"]').fill('demo@example.com');
    await page.locator('input[type="password"]').fill('password123');
    await page.getByRole('button', { name: /sign in/i }).click();
    await expect(page).toHaveURL(/\/dashboard/);
  });
});
