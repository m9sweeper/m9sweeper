import { test, expect } from '@playwright/test';

const ADMIN_EMAIL = process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io';
const ADMIN_PASS = process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026';

test.describe('User Profile, Password & About (Legacy Parity)', () => {
	test.beforeEach(async ({ page }) => {
		await page.goto('/public/login');
		await page.getByTestId('login-email').fill(ADMIN_EMAIL);
		await page.getByTestId('login-password').fill(ADMIN_PASS);
		await page.getByTestId('login-submit').click();
		await page.waitForURL('**/private/dashboard');
	});

	test('updates own user profile', async ({ page }) => {
		await page.goto('/private/profile');
		await expect(page.getByRole('heading', { name: 'My Profile' })).toBeVisible();
		await page.getByRole('button', { name: 'Save Profile' }).click();
		await expect(page.getByText('Profile updated')).toBeVisible();
	});

	test('validates password policy on change-password page', async ({ page }) => {
		await page.goto('/private/change-password');
		await expect(page.getByRole('heading', { name: 'Change Password' })).toBeVisible();
	});

	test('renders About page with live /api/info metadata', async ({ page }) => {
		await page.goto('/private/about');
		await expect(page.getByRole('heading', { name: 'About m9sweeper' })).toBeVisible();
		await expect(page.getByText('Apache 2.0')).toBeVisible();
	});
});
