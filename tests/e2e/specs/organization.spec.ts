import { test, expect } from '@playwright/test';

const ADMIN_EMAIL = process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io';
const ADMIN_PASS = process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026';

test.describe('Organization Admin Full Parity (9 Domains)', () => {
	test.beforeEach(async ({ page }) => {
		await page.goto('/public/login');
		await page.getByTestId('login-email').fill(ADMIN_EMAIL);
		await page.getByTestId('login-password').fill(ADMIN_PASS);
		await page.getByTestId('login-submit').click();
		await page.waitForURL('**/private/dashboard');
	});

	test('navigates all 9 organization tabs', async ({ page }) => {
		const tabs = [
			'policies',
			'exceptions',
			'docker-registries',
			'falco',
			'users',
			'single-sign-on',
			'api-key',
			'audit-logs',
			'settings'
		];
		await page.goto('/private/policies');
		for (const tab of tabs) {
			await page.getByTestId(`org-tab-${tab}`).click();
			await expect(page).toHaveURL(new RegExp(`/private/${tab}`));
		}
	});

	test('creates an API key with one-time secret reveal and verifies Audit Logs CSV', async ({ page }) => {
		await page.goto('/private/api-key');
		await page.getByTestId('org-create-btn').click();
		await page.locator('.modal-box input').first().fill('e2e-test-key');
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByTestId('revealed-api-key')).toContainText('m9s_');

		const csv = await page.request.get('/api/audit-logs/download');
		expect(csv.ok()).toBeTruthy();
		expect(await csv.text()).toContain('entity_type');
	});

	test('creates a Policy and an Override Exception', async ({ page }) => {
		await page.goto('/private/policies');
		await page.getByTestId('org-create-btn').click();
		await page.locator('.modal-box input').first().fill('E2E Strict Policy');
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('E2E Strict Policy')).toBeVisible();

		await page.goto('/private/exceptions');
		await page.getByTestId('org-create-btn').click();
		await page.locator('.modal-box input').first().fill('E2E Override Exception');
		await page.locator('.modal-box select').first().selectOption('override');
		await page.getByRole('button', { name: 'Save' }).click();
		await expect(page.getByText('E2E Override Exception').first()).toBeVisible();
	});
});
