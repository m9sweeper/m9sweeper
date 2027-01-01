import { defineConfig } from '@playwright/test';

const configuredWorkers = Number(process.env.PLAYWRIGHT_WORKERS ?? '1');
const workers = Number.isFinite(configuredWorkers) && configuredWorkers >= 1 ? configuredWorkers : 1;

// Keep Chromium stable and memory-lean inside Linux containers & GitHub free-tier runners
// (avoids /dev/shm exhaustion and multi-browser RAM spikes over shared cluster state).
const chromiumArgs =
	process.platform === 'linux'
		? ['--disable-dev-shm-usage', '--disable-gpu', '--no-sandbox']
		: [];

export default defineConfig({
	testDir: './specs',
	timeout: 60_000,
	workers,
	retries: process.env.CI ? 2 : 0,
	use: {
		baseURL: process.env.M9_BASE_URL ?? 'http://127.0.0.1:3000',
		trace: 'on-first-retry',
		screenshot: 'only-on-failure',
		launchOptions: {
			args: chromiumArgs,
			...(process.env.PLAYWRIGHT_EXECUTABLE_PATH
				? { executablePath: process.env.PLAYWRIGHT_EXECUTABLE_PATH }
				: {})
		}
	},
	reporter: [['list'], ['html', { open: 'never' }]]
});
