import { chromium } from '@playwright/test';
import fs from 'node:fs/promises';
import path from 'node:path';

const BASE_URL = process.env.M9_BASE_URL ?? 'http://127.0.0.1:3000';
const OUT_DIR = path.resolve(import.meta.dirname, '../static/images/generated');

const PAGES: Array<{ slug: string; route: string }> = [
	{ slug: 'dashboard', route: '/private/dashboard' },
	{ slug: 'cluster-summary', route: '/private/clusters/1/summary' },
	{ slug: 'cluster-images', route: '/private/clusters/1/images' },
	{ slug: 'cluster-gatekeeper', route: '/private/clusters/1/gatekeeper' },
	{ slug: 'cluster-kubesec', route: '/private/clusters/1/kubesec' },
	{ slug: 'cluster-falco', route: '/private/clusters/1/falco' },
	{ slug: 'cluster-reports', route: '/private/clusters/1/reports' },
	{ slug: 'org-policies', route: '/private/policies' },
	{ slug: 'org-exceptions', route: '/private/exceptions' },
	{ slug: 'org-sso', route: '/private/single-sign-on' }
];

async function main() {
	await fs.mkdir(OUT_DIR, { recursive: true });
	const browser = await chromium.launch();
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();

	// Login with seeded super admin
	await page.goto(`${BASE_URL}/public/login`);
	await page.getByTestId('login-email').fill(process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io');
	await page.getByTestId('login-password').fill(process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026');
	await page.getByTestId('login-submit').click();
	await page.waitForURL('**/private/dashboard');

	for (const theme of ['light', 'dark'] as const) {
		await page.evaluate((t) => document.documentElement.setAttribute('data-theme', t), theme);
		for (const item of PAGES) {
			await page.goto(`${BASE_URL}${item.route}`, { waitUntil: 'networkidle' });
			const outFile = path.join(OUT_DIR, `${item.slug}-${theme}.png`);
			await page.screenshot({ path: outFile, fullPage: true });
			console.log(`Captured ${outFile}`);
		}
	}

	await browser.close();
}

main().catch((err) => {
	console.error(err);
	process.exit(1);
});
