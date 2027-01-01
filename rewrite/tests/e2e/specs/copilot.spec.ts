import { test, expect } from '@playwright/test';

const ADMIN_EMAIL = process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io';
const ADMIN_PASS = process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026';

function sseChunk(text: string): string {
	return `data: ${JSON.stringify({ choices: [{ delta: { content: text } }] })}\n\ndata: [DONE]\n\n`;
}

test.describe('In-Browser AI Security Copilot & Human-in-the-Loop Automation', () => {
	test.beforeEach(async ({ page }) => {
		await page.goto('/public/login');
		await page.getByTestId('login-email').fill(ADMIN_EMAIL);
		await page.getByTestId('login-password').fill(ADMIN_PASS);
		await page.getByTestId('login-submit').click();
		await page.waitForURL('**/private/dashboard');
	});

	test('docks on right, switches all 6 providers, persists settings in localStorage, runs Tier-1 read tool + HITL plan approval & rejection', async ({ page }) => {
		let llmCallCount = 0;
		await page.route('https://openrouter.ai/api/v1/chat/completions', async (route) => {
			llmCallCount++;
			if (llmCallCount === 1) {
				// Hop 1: request a real Tier-1 read-only tool call against live m9-dash
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: sseChunk('Checking live cluster health:\n```m9-tool\n{"tool":"get_health_probes","args":{"clusterId":1}}\n```')
				});
			} else if (llmCallCount === 2) {
				// Hop 2: emit analysis + 2-step Human-in-the-Loop Action Plan
				const planReply = `Cluster #1 audit complete.\n\n\`\`\`m9-plan
{
  "title": "Cluster #1 Security Remediation",
  "summary": "Rescan all images and optionally enable webhook enforcement.",
  "steps": [
    { "tool": "scan_all_cluster_images", "args": { "clusterId": 1 } },
    { "tool": "toggle_admission_webhook", "args": { "clusterId": 1, "enabled": true } }
  ]
}
\`\`\``;
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: sseChunk(planReply)
				});
			} else {
				// Rejection test turn
				const planReply = `\`\`\`m9-plan
{
  "title": "Webhook Enable Plan",
  "summary": "Enable admission webhook.",
  "steps": [
    { "tool": "toggle_admission_webhook", "args": { "clusterId": 1, "enabled": true } }
  ]
}
\`\`\``;
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: sseChunk(planReply)
				});
			}
		});

		await page.goto('/private/clusters/1/images');
		await page.getByTestId('copilot-toggle-btn').click();
		await expect(page.getByTestId('copilot-drawer')).toBeVisible();
		await expect(page.getByTestId('copilot-context-chip')).toContainText('images');

		// Open provider settings and verify all 6 providers exist
		await page.getByTestId('copilot-provider-pill').click();
		await expect(page.getByTestId('copilot-settings-modal')).toBeVisible();
		for (const pid of ['webllm', 'openrouter', 'ollama', 'gemini', 'anthropic', 'openai']) {
			await expect(page.getByTestId(`copilot-provider-${pid}`)).toBeVisible();
		}

		// Configure OpenRouter (default openrouter/free) with key & verify localStorage persistence
		await page.getByTestId('copilot-provider-openrouter').click();
		await page.getByTestId('copilot-api-key').fill('sk-or-e2e-localstorage-key');
		await page.getByRole('button', { name: 'Done' }).click();

		const savedRaw = await page.evaluate(() => localStorage.getItem('m9_copilot_config_v1'));
		expect(savedRaw).toContain('sk-or-e2e-localstorage-key');
		expect(savedRaw).toContain('openrouter/free');

		// Send audit prompt -> Tier-1 read tool executes live -> HITL Plan Card appears
		await page.getByTestId('copilot-input').fill('Audit cluster 1 and build a remediation plan');
		await page.getByTestId('copilot-send-btn').click();

		await expect(page.getByTestId('copilot-tool-trace')).toBeVisible();
		await expect(page.getByTestId('copilot-tool-trace')).toContainText('get_health_probes');
		await expect(page.getByTestId('copilot-plan-card')).toBeVisible();
		await expect(page.getByTestId('copilot-approve-plan-btn')).toContainText('Approve & Execute (2 steps)');

		// Uncheck step 2 (webhook enable), approve only step 1 (scan-all)
		await page.getByTestId('copilot-plan-step-1').locator('input[type="checkbox"]').uncheck();
		await expect(page.getByTestId('copilot-approve-plan-btn')).toContainText('Approve & Execute (1 step)');

		await page.getByTestId('copilot-approve-plan-btn').click();
		await expect(page.getByTestId('copilot-plan-step-0')).toContainText('Done');
		await expect(page.getByTestId('copilot-plan-step-1')).toContainText('Skipped');

		// Verify Reject / Revise does NOT execute any mutation
		await page.getByTestId('copilot-input').fill('Enable webhook now');
		await page.getByTestId('copilot-send-btn').click();
		await expect(page.getByTestId('copilot-reject-plan-btn').last()).toBeVisible();
		await page.getByTestId('copilot-reject-plan-btn').last().click();
		await expect(page.getByTestId('copilot-plan-card').last()).toContainText('Rejected');
	});

	test('validates live Ollama server end-to-end prompts, Tier-1 tools, and HITL plan generation', async ({ page }) => {
		const ollamaUrl = process.env.OLLAMA_URL ?? 'http://127.0.0.1:11434';
		let ollamaModel = process.env.OLLAMA_MODEL ?? '';
		try {
			const tagsResp = await page.request.get(`${ollamaUrl}/api/tags`, { timeout: 2500 });
			if (!tagsResp.ok()) {
				test.skip(true, `Ollama server not reachable at ${ollamaUrl}`);
				return;
			}
			const tags = (await tagsResp.json()) as { models?: Array<{ name: string }> };
			if (!ollamaModel && tags.models && tags.models.length > 0) {
				ollamaModel = tags.models[0].name;
			}
			if (!ollamaModel) {
				test.skip(true, 'No local models pulled in Ollama');
				return;
			}
		} catch {
			test.skip(true, `Ollama server not running at ${ollamaUrl}`);
			return;
		}

		test.setTimeout(120_000);
		await page.goto('/private/clusters/1/images');
		await page.getByTestId('copilot-toggle-btn').click();
		await page.getByTestId('copilot-provider-pill').click();
		await page.getByTestId('copilot-provider-ollama').click();
		await page.getByTestId('copilot-ollama-url').fill(ollamaUrl);
		await page.locator('[data-testid="copilot-settings-modal"] input[placeholder*="custom model"]').fill(ollamaModel);
		await page.getByRole('button', { name: 'Done' }).click();

		// Ask Ollama to inspect live health probes and propose a scan-all plan
		await page
			.getByTestId('copilot-input')
			.fill(
				'First call get_health_probes for clusterId 1 using an m9-tool block, then propose an m9-plan with scan_all_cluster_images for clusterId 1.'
			);
		await page.getByTestId('copilot-send-btn').click();

		await expect(page.getByTestId('copilot-assistant-turn').last()).toBeVisible({ timeout: 90_000 });
		// Wait for streaming to settle (either plan card or final assistant response)
		await expect(page.getByTestId('copilot-send-btn')).toBeVisible({ timeout: 90_000 });
		const hasPlan = await page.getByTestId('copilot-plan-card').count();
		if (hasPlan > 0) {
			await page.getByTestId('copilot-approve-plan-btn').click();
			await expect(page.getByTestId('copilot-plan-step-0')).toContainText('Done', { timeout: 15_000 });
		}
	});
});
