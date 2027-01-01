import { test, expect } from '@playwright/test';

const ADMIN_EMAIL = process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io';
const ADMIN_PASS = process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026';

test.describe('Cluster Workspace Full Parity (10 Tabs + 8 Reports)', () => {
	test.beforeEach(async ({ page }) => {
		await page.goto('/public/login');
		await page.getByTestId('login-email').fill(ADMIN_EMAIL);
		await page.getByTestId('login-password').fill(ADMIN_PASS);
		await page.getByTestId('login-submit').click();
		await page.waitForURL('**/private/dashboard');
	});

	test('navigates all 10 cluster tabs without errors', async ({ page }) => {
		const tabs = [
			'summary',
			'info',
			'images',
			'kubernetes-namespaces',
			'gatekeeper',
			'kubesec',
			'falco',
			'kubebench',
			'kubehunter',
			'reports'
		];
		await page.goto('/private/clusters/1/summary');
		await expect(page.getByTestId('cluster-title')).toBeVisible();

		for (const tab of tabs) {
			await page.getByTestId(`cluster-tab-${tab}`).click();
			await expect(page).toHaveURL(new RegExp(`/private/clusters/1/${tab}`));
		}
	});

	test('scores a Kubernetes manifest natively with Rust Kubesec', async ({ page }) => {
		await page.goto('/private/clusters/1/kubesec');
		await page.getByTestId('kubesec-run-btn').click();
		await expect(page.getByText(/Score:/)).toBeVisible();
	});

	test('lists all 5 embedded Rego v1 Gatekeeper blueprints and live status + enforcement selector', async ({ page }) => {
		await page.goto('/private/clusters/1/gatekeeper');
		await expect(page.getByTestId('gk-status-badge')).toBeVisible();
		await expect(page.getByTestId('gk-enforcement-select')).toBeVisible();
		await expect(page.getByText('Embedded Rego v1 Blueprints (5)')).toBeVisible();
		await expect(page.locator('summary', { hasText: 'k8srequiredlabels' })).toBeVisible();
		await expect(page.locator('summary', { hasText: 'k8spspprivilegedcontainer' })).toBeVisible();
	});

	test('verifies Falco UI: events table, full notification settings form, and Falcosidekick webhook setup', async ({ page }) => {
		await page.goto('/private/clusters/1/falco');
		await expect(page.getByTestId('falco-settings-card')).toBeVisible();
		await expect(page.getByTestId('falco-webhook-setup')).toBeVisible();
		await expect(page.getByTestId('falco-webhook-setup')).toContainText('/api/falco/1/create');
		await page.getByTestId('falco-save-settings-btn').click();
		await expect(page.getByText('Cluster Falco notification settings saved')).toBeVisible();
	});

	test('queues an image for Trivy scan, triggers Scan All, inspects CVE modal, and verifies Reports + Printable Security Audit Report', async ({ page }) => {
		await page.goto('/private/clusters/1/images');
		await page.getByPlaceholder(/Add image/).fill('docker.io/library/alpine:3.21');
		await page.getByRole('button', { name: '+ Queue Scan' }).click();
		await expect(page.getByText('Image queued for Trivy scan')).toBeVisible();

		await page.getByTestId('scan-all-btn').click();
		await expect(page.getByText(/Queued \d+ image/)).toBeVisible();

		await page.getByRole('button', { name: 'Inspect' }).first().click();
		await expect(page.getByText('Image Scan Details & CVEs')).toBeVisible();

		await page.goto('/private/clusters/1/reports');
		await page.getByRole('button', { name: 'Worst Images' }).click();
		await page.getByRole('button', { name: 'Security Audit Report' }).click();
		await expect(page.getByRole('link', { name: 'Open Printable Report' })).toBeVisible();

		const htmlResp = await page.request.get('/api/reports/security-audit-report?clusterId=1');
		expect(htmlResp.ok()).toBeTruthy();
		expect(await htmlResp.text()).toContain('m9sweeper Security Audit Report');

		// Verify Multi-Cluster Drift Diff UI + SARIF 2.1.0 export
		await page.getByRole('button', { name: 'Diff By Date' }).click();
		await expect(page.getByTestId('drift-diff-panel')).toBeVisible();
		await expect(page.getByTestId('download-sarif-btn')).toBeVisible();

		const sarifResp = await page.request.get('/api/reports/sarif?clusterId=1');
		expect(sarifResp.ok()).toBeTruthy();
		const sarif = (await sarifResp.json()) as { version: string; runs: Array<{ tool: { driver: { name: string } } }> };
		expect(sarif.version).toBe('2.1.0');
		expect(sarif.runs[0].tool.driver.name).toBe('m9sweeper');
	});

	test('verifies Cluster Info 6 live component health probes and one-click install guides', async ({ page }) => {
		await page.goto('/private/clusters/1/info');
		await expect(page.getByTestId('health-probes-grid')).toBeVisible();
		await expect(page.getByTestId('install-guides-card')).toBeVisible();
		await page.getByTestId('refresh-probes-btn').click();
		await expect(page.getByText('Live component health probes refreshed')).toBeVisible();
	});

	test('verifies RBAC & PSA Posture Audit card and CycloneDX SBOM package search & export UI', async ({ page }) => {
		await page.goto('/private/clusters/1/summary');
		const postureCard = page.getByTestId('posture-audit-card');
		await expect(postureCard).toBeVisible();
		await expect(postureCard).toContainText('RBAC');
		await expect(postureCard).toContainText('PSA');

		await page.goto('/private/clusters/1/images');
		await expect(page.getByTestId('sbom-search-card')).toBeVisible();
		await page.getByTestId('sbom-package-input').fill('openssl');
		await page.getByTestId('sbom-version-input').fill('3.0.15');
		await page.getByTestId('sbom-search-btn').click();

		const results = page.getByTestId('sbom-search-results');
		await expect(results).toBeVisible();
		await expect(results).toContainText('ghcr.io/demo/legacy-api:0.9.1');
		await expect(results).toContainText('3.0.14-r0');

		// Filter below installed version -> 0 matches
		await page.getByTestId('sbom-version-input').fill('3.0.10');
		await page.getByTestId('sbom-search-btn').click();
		await expect(results).toContainText('No images matched');

		// Inspect legacy-api image modal and verify CycloneDX SBOM export button
		const legacyRow = page.locator('tr', { hasText: 'demo/legacy-api:0.9.1' }).first();
		await legacyRow.getByRole('button', { name: 'Inspect' }).click();
		await expect(page.getByTestId('export-sbom-btn')).toBeVisible();
	});
});
