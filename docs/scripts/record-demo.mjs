import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';

const require = createRequire('/mnt/c/Users/jacob/projects/m9sweeper/rewrite/tests/e2e/package.json');
const { chromium } = require('@playwright/test');

const BASE_URL = process.env.M9_BASE_URL ?? 'http://127.0.0.1:3000';
const FFMPEG = process.env.FFMPEG_BIN ?? 'ffmpeg';
const ASSETS_DIR = '/mnt/c/Users/jacob/projects/m9sweeper/rewrite/docs/assets';
const SCREENSHOTS_DIR = '/mnt/c/Users/jacob/projects/m9sweeper/rewrite/docs/static/images/generated';
const VIDEO_DIR = '/tmp/m9-demo-video';

async function pause(ms) {
	await new Promise((r) => setTimeout(r, ms));
}

async function main() {
	await fs.mkdir(ASSETS_DIR, { recursive: true });
	await fs.mkdir(SCREENSHOTS_DIR, { recursive: true });
	await fs.rm(VIDEO_DIR, { recursive: true, force: true });
	await fs.mkdir(VIDEO_DIR, { recursive: true });

	const browser = await chromium.launch();
	const context = await browser.newContext({
		viewport: { width: 1280, height: 720 },
		recordVideo: { dir: VIDEO_DIR, size: { width: 1280, height: 720 } }
	});
	const page = await context.newPage();

	// 1. Login
	await page.goto(`${BASE_URL}/public/login`, { waitUntil: 'networkidle' });
	await pause(700);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'login-light.png') });
	await page.getByTestId('login-email').fill('super.admin@m9sweeper.io');
	await page.getByTestId('login-password').fill('ChangeMeImmediately!2026');
	await page.getByTestId('login-submit').click();
	await page.waitForURL('**/private/dashboard');
	await page.waitForLoadState('networkidle');
	await pause(900);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'dashboard-light.png') });

	// 2. Cluster Summary & Images
	await page.goto(`${BASE_URL}/private/clusters/1/summary`, { waitUntil: 'networkidle' });
	await pause(900);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'cluster-summary-light.png') });
	await page.getByTestId('cluster-tab-images').click();
	await pause(900);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'cluster-images-light.png') });

	// 3. Gatekeeper Rego v1 Blueprints
	await page.getByTestId('cluster-tab-gatekeeper').click();
	await pause(900);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'gatekeeper-light.png') });

	// 4. Native Rust Kubesec live scoring
	await page.getByTestId('cluster-tab-kubesec').click();
	await pause(500);
	await page.getByTestId('kubesec-run-btn').click();
	await page.getByText(/Score:/).waitFor({ state: 'visible' });
	await pause(1000);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'kubesec-light.png'), fullPage: true });

	// 5. Reports & Org Exceptions
	await page.getByTestId('cluster-tab-reports').click();
	await pause(800);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'reports-light.png') });
	await page.goto(`${BASE_URL}/private/exceptions`, { waitUntil: 'networkidle' });
	await pause(800);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'org-exceptions-light.png') });

	// 6. Dark mode toggle
	await page.getByTestId('theme-toggle').click();
	await page.goto(`${BASE_URL}/private/dashboard`, { waitUntil: 'networkidle' });
	await pause(900);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'dashboard-dark.png') });

	// 7. Embedded /docs search
	await page.goto(`${BASE_URL}/docs/`, { waitUntil: 'networkidle' });
	await pause(700);
	await page.getByPlaceholder('Search docs...').fill('Kubesec');
	await pause(900);
	await page.screenshot({ path: path.join(SCREENSHOTS_DIR, 'docs-search-light.png') });

	const videoPath = await page.video().path();
	await context.close();
	await browser.close();

	const palette = '/tmp/m9-palette.png';
	const outGif = path.join(ASSETS_DIR, 'm9sweeper-v2-demo.gif');

	execFileSync(FFMPEG, [
		'-y', '-i', videoPath,
		'-vf', 'fps=10,scale=960:-1:flags=lanczos,palettegen=stats_mode=diff',
		palette
	], { stdio: 'inherit' });

	execFileSync(FFMPEG, [
		'-y', '-i', videoPath, '-i', palette,
		'-lavfi', 'fps=10,scale=960:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=bayer:bayer_scale=5',
		outGif
	], { stdio: 'inherit' });

	const stat = await fs.stat(outGif);
	console.log(`Generated ${outGif} (${Math.round(stat.size / 1024)} KB)`);
}

main().catch((err) => {
	console.error(err);
	process.exit(1);
});
