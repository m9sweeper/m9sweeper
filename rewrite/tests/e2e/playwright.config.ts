import { defineConfig } from '@playwright/test';

export default defineConfig({
	testDir: './specs',
	timeout: 60_000,
	retries: process.env.CI ? 2 : 0,
	use: {
		baseURL: process.env.M9_BASE_URL ?? 'http://127.0.0.1:3000',
		trace: 'on-first-retry',
		screenshot: 'only-on-failure',
		...(process.env.PLAYWRIGHT_EXECUTABLE_PATH
			? { launchOptions: { executablePath: process.env.PLAYWRIGHT_EXECUTABLE_PATH } }
			: {})
	},
	reporter: [['list'], ['html', { open: 'never' }]]
});
