import { test, expect } from '@playwright/test';

test.describe('m9sweeper v2 End-to-End Suite', () => {
	test('serves health, OpenAPI 3.1, and embedded /docs search', async ({ request, page }) => {
		const info = await request.get('/api/info');
		expect(info.ok()).toBeTruthy();

		const openapi = await request.get('/api/openapi.json');
		expect(openapi.ok()).toBeTruthy();

		await page.goto('/docs/');
		await expect(page.getByText('m9sweeper v2 Docs')).toBeVisible();
		await page.getByPlaceholder('Search docs...').fill('Kubesec');
		await expect(page.locator('#search-results').getByText('Native Rust Kubesec Scoring')).toBeVisible();
		await page.locator('aside').getByRole('link', { name: 'Native Rust Kubesec Scoring', exact: true }).click();
		await expect(page.locator('h1')).toHaveText('Native Rust Kubesec Scoring');
	});

	test('login, cluster workspace tabs, native Kubesec, and org admin', async ({ page }) => {
		await page.goto('/public/login');
		await page.getByTestId('login-email').fill(process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io');
		await page.getByTestId('login-password').fill(process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026');
		await page.getByTestId('login-submit').click();
		await page.waitForURL('**/private/dashboard');

		await page.goto('/private/clusters/1/kubesec');
		await page.getByTestId('kubesec-run-btn').click();
		await expect(page.getByText(/Score:/)).toBeVisible();

		await page.goto('/private/policies');
		await expect(page.getByTestId('org-create-btn')).toBeVisible();
	});
});
