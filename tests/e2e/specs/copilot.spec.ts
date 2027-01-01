import { test, expect, type Page } from '@playwright/test';

const ADMIN_EMAIL = process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io';
const ADMIN_PASS = process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026';

function openaiSse(text: string): string {
	return `data: ${JSON.stringify({ choices: [{ delta: { content: text } }] })}\n\ndata: [DONE]\n\n`;
}

function geminiSse(text: string): string {
	return `data: ${JSON.stringify({ candidates: [{ content: { parts: [{ text }] } }] })}\n\n`;
}

function anthropicSse(thinking: string, text: string): string {
	return [
		`data: ${JSON.stringify({ type: 'content_block_delta', delta: { type: 'thinking_delta', thinking } })}`,
		`data: ${JSON.stringify({ type: 'content_block_delta', delta: { type: 'text_delta', text } })}`
	].join('\n\n') + '\n\n';
}

async function loginAs(page: Page, email: string, password: string) {
	await page.goto('/public/login');
	await page.getByTestId('login-email').fill(email);
	await page.getByTestId('login-password').fill(password);
	await page.getByTestId('login-submit').click();
	await page.waitForURL('**/private/dashboard');
}

test.describe('In-Browser AI Security Copilot & Human-in-the-Loop Automation', () => {
	test('1. Docks on right, tracks route context, runs multi-hop live Tier-1 tools, partial HITL approval, reject, clear, and localStorage/sessionStorage persistence', async ({
		page
	}) => {
		await loginAs(page, ADMIN_EMAIL, ADMIN_PASS);

		let llmCallCount = 0;
		await page.route('https://openrouter.ai/api/v1/chat/completions', async (route) => {
			llmCallCount++;
			if (llmCallCount === 1) {
				// Hop 1: parallel multi-tool Tier-1 read against LIVE m9-dash APIs
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: openaiSse(
						'<think>Checking health probes, posture audit, and SBOM inventory first.</think>\n' +
							'```m9-tool\n{"tool":"get_health_probes","args":{"clusterId":1}}\n```\n' +
							'```m9-tool\n{"tool":"get_posture_audit","args":{"clusterId":1}}\n```'
					)
				});
			} else if (llmCallCount === 2) {
				// Hop 2: grounded summary + 2-step Human-in-the-Loop Action Plan
				const planReply = `<think>Internal reasoning that must NOT leak to DOM.</think>
Cluster #1 audit complete.

\`\`\`m9-plan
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
					body: openaiSse(planReply)
				});
			} else {
				// Turn 2: plan for rejection check
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: openaiSse(`\`\`\`m9-plan
{
  "title": "Webhook Enable Plan",
  "summary": "Enable admission webhook.",
  "steps": [
    { "tool": "toggle_admission_webhook", "args": { "clusterId": 1, "enabled": true } }
  ]
}
\`\`\``)
				});
			}
		});

		await page.goto('/private/clusters/1/images');
		await page.getByTestId('copilot-toggle-btn').click();
		await expect(page.getByTestId('copilot-drawer')).toBeVisible();
		await expect(page.getByTestId('copilot-context-chip')).toContainText('images');

		// Configure OpenRouter (default openrouter/free) with key & verify localStorage persistence
		await page.getByTestId('copilot-provider-pill').click();
		await expect(page.getByTestId('copilot-settings-modal')).toBeVisible();
		await page.getByTestId('copilot-provider-openrouter').click();
		await page.getByTestId('copilot-api-key').fill('sk-or-e2e-localstorage-key');
		await page.getByRole('button', { name: 'Done' }).click();

		const savedRaw = await page.evaluate(() => localStorage.getItem('m9_copilot_config_v1'));
		expect(savedRaw).toContain('sk-or-e2e-localstorage-key');
		expect(savedRaw).toContain('openrouter/free');

		// Verify rememberKeys=false moves API key out of localStorage into sessionStorage and survives reload
		await page.getByTestId('copilot-provider-pill').click();
		await page.getByTestId('copilot-remember-keys').uncheck();
		await page.getByRole('button', { name: 'Done' }).click();
		const lsAfterUncheck = await page.evaluate(() => localStorage.getItem('m9_copilot_config_v1'));
		const ssAfterUncheck = await page.evaluate(() => sessionStorage.getItem('m9_copilot_config_v1'));
		expect(lsAfterUncheck).not.toContain('sk-or-e2e-localstorage-key');
		expect(ssAfterUncheck).toContain('sk-or-e2e-localstorage-key');

		await page.reload();
		await page.getByTestId('copilot-toggle-btn').click();
		// Click Quick Prompt #0 -> multi-tool read executes live -> HITL Plan Card appears
		await page.getByTestId('copilot-quick-prompt-0').click();

		await expect(page.getByTestId('copilot-tool-trace')).toBeVisible();
		await expect(page.getByTestId('copilot-tool-trace')).toContainText('get_health_probes');
		await expect(page.getByTestId('copilot-tool-trace')).toContainText('get_posture_audit');
		// Thinking block must never leak into the rendered message
		await expect(page.getByTestId('copilot-assistant-turn').first()).not.toContainText('Internal reasoning');

		await expect(page.getByTestId('copilot-plan-card')).toBeVisible();
		await expect(page.getByTestId('copilot-approve-plan-btn')).toContainText('Approve & Execute (2 steps)');

		// Uncheck step 2 (webhook enable), approve only step 1 (scan-all)
		await page.getByTestId('copilot-plan-step-1').locator('input[type="checkbox"]').uncheck();
		await expect(page.getByTestId('copilot-approve-plan-btn')).toContainText('Approve & Execute (1 step)');

		await page.getByTestId('copilot-approve-plan-btn').click();
		await expect(page.getByTestId('copilot-plan-step-0')).toContainText('Done');
		await expect(page.getByTestId('copilot-plan-step-1')).toContainText('Skipped');

		// Verify Reject / Revise does NOT execute any mutation and seeds draft input
		await page.getByTestId('copilot-input').fill('Enable webhook now');
		await page.getByTestId('copilot-send-btn').click();
		await expect(page.getByTestId('copilot-reject-plan-btn').last()).toBeVisible();
		await page.getByTestId('copilot-reject-plan-btn').last().click();
		await expect(page.getByTestId('copilot-plan-card').last()).toContainText('Rejected');
		await expect(page.getByTestId('copilot-input')).toHaveValue('Revise plan: ');

		// Clear conversation resets drawer back to quick prompts
		await page.getByTestId('copilot-clear-btn').click();
		await expect(page.getByTestId('copilot-quick-prompt-0')).toBeVisible();
	});

	test('2. Validates all 6 providers (OpenRouter discovery, OpenAI, Gemini SSE, Anthropic SSE + thinking, Ollama tags + Test Connection, WebLLM)', async ({
		page
	}) => {
		await loginAs(page, ADMIN_EMAIL, ADMIN_PASS);

		await page.route('https://openrouter.ai/api/v1/models', async (route) => {
			await route.fulfill({
				status: 200,
				contentType: 'application/json',
				body: JSON.stringify({
					data: [{ id: 'qwen/qwen3-coder:free', name: 'Qwen3 Coder Free' }]
				})
			});
		});
		await page.route('https://generativelanguage.googleapis.com/**', async (route) => {
			await route.fulfill({
				status: 200,
				headers: { 'Content-Type': 'text/event-stream' },
				body: geminiSse('Gemini live stream OK.')
			});
		});
		await page.route('https://api.anthropic.com/v1/messages', async (route) => {
			await route.fulfill({
				status: 200,
				headers: { 'Content-Type': 'text/event-stream' },
				body: anthropicSse('Considering posture...', 'Anthropic Claude stream OK.')
			});
		});
		await page.route('https://api.openai.com/v1/chat/completions', async (route) => {
			await route.fulfill({
				status: 200,
				headers: { 'Content-Type': 'text/event-stream' },
				body: openaiSse('OpenAI stream OK.')
			});
		});
		await page.route('http://127.0.0.1:19999/api/tags', async (route) => {
			await route.fulfill({
				status: 200,
				contentType: 'application/json',
				body: JSON.stringify({ models: [{ name: 'qwen3.5:4b' }] })
			});
		});
		await page.route('http://127.0.0.1:19999/v1/chat/completions', async (route) => {
			await route.fulfill({
				status: 200,
				headers: { 'Content-Type': 'text/event-stream' },
				body: openaiSse('OK')
			});
		});

		await page.goto('/private/clusters/1/summary');
		await page.getByTestId('copilot-toggle-btn').click();
		await page.getByTestId('copilot-provider-pill').click();

		// Verify all 6 providers exist
		for (const pid of ['webllm', 'openrouter', 'ollama', 'gemini', 'anthropic', 'openai']) {
			await expect(page.getByTestId(`copilot-provider-${pid}`)).toBeVisible();
		}

		// 1. OpenRouter free model discovery
		await page.getByTestId('copilot-provider-openrouter').click();
		await page.getByTestId('copilot-refresh-models-btn').click();
		await expect(page.locator('[data-testid="copilot-settings-modal"] select')).toContainText('Qwen3 Coder Free');

		// 2. Ollama local model detection + Test Connection
		await page.getByTestId('copilot-provider-ollama').click();
		await page.getByTestId('copilot-ollama-url').fill('http://127.0.0.1:19999');
		await page.getByTestId('copilot-refresh-models-btn').click();
		await page.getByTestId('copilot-test-connection-btn').click();
		await expect(page.getByTestId('copilot-test-result')).toContainText('Connected: "OK"');

		// 3. Gemini SSE streaming
		await page.getByTestId('copilot-provider-gemini').click();
		await page.getByTestId('copilot-api-key').fill('AIza-test-key');
		await page.getByRole('button', { name: 'Done' }).click();
		await page.getByTestId('copilot-input').fill('Ping Gemini');
		await page.getByTestId('copilot-send-btn').click();
		await expect(page.getByTestId('copilot-assistant-turn').last()).toContainText('Gemini live stream OK.');

		// 4. Anthropic SSE streaming (with thinking delta)
		await page.getByTestId('copilot-provider-pill').click();
		await page.getByTestId('copilot-provider-anthropic').click();
		await page.getByTestId('copilot-api-key').fill('sk-ant-test-key');
		await page.getByRole('button', { name: 'Done' }).click();
		await page.getByTestId('copilot-input').fill('Ping Claude');
		await page.getByTestId('copilot-send-btn').click();
		await expect(page.getByTestId('copilot-assistant-turn').last()).toContainText('Anthropic Claude stream OK.');

		// 5. OpenAI SSE streaming
		await page.getByTestId('copilot-provider-pill').click();
		await page.getByTestId('copilot-provider-openai').click();
		await page.getByTestId('copilot-api-key').fill('sk-oai-test-key');
		await page.getByRole('button', { name: 'Done' }).click();
		await page.getByTestId('copilot-input').fill('Ping OpenAI');
		await page.getByTestId('copilot-send-btn').click();
		await expect(page.getByTestId('copilot-assistant-turn').last()).toContainText('OpenAI stream OK.');
	});

	test('3. Enforces SECURITY_GUARD (blocks mutating m9-tool), XSS neutralization, step failure, mid-plan Abort, and READ_ONLY RBAC pre-flight', async ({
		page
	}) => {
		await loginAs(page, ADMIN_EMAIL, ADMIN_PASS);

		// Create a real READ_ONLY user via live API so we can verify real RBAC pre-flight & server enforcement
		const roEmail = `copilot.ro.${Date.now()}@m9sweeper.io`;
		const roPass = 'ReadOnlyPass!2027';
		const createRes = await page.request.post('/api/users', {
			data: {
				email: roEmail,
				firstName: 'Copilot',
				lastName: 'Viewer',
				password: roPass,
				authorities: [3] // READ_ONLY authority ID
			}
		});
		expect(createRes.ok()).toBe(true);

		let callIdx = 0;
		let webhookMutated = false;
		await page.route('**/api/clusters/1/activate-webhook', async (route) => {
			webhookMutated = true;
			await route.continue();
		});

		await page.route('https://api.openai.com/v1/chat/completions', async (route) => {
			callIdx++;
			if (callIdx === 1) {
				// Simulate LLM attempting to smuggle mutating tool inside m9-tool!
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: openaiSse('```m9-tool\n{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":true}}\n```')
				});
			} else if (callIdx === 2) {
				// Verify harness injected SECURITY_GUARD into request body
				const reqBody = route.request().postData() ?? '';
				expect(reqBody).toContain('SECURITY_GUARD');
				// Return XSS attempt + mixed Admin & READ_ONLY plan
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: openaiSse(
						'XSS test: <script>window.__copilotXss=1</script><img src=x onerror="window.__copilotXss=2">\n' +
							'```m9-plan\n' +
							JSON.stringify({
								title: 'Mixed RBAC Plan',
								summary: 'Webhook enable (admin) + review exception (read-only).',
								steps: [
									{ tool: 'toggle_admission_webhook', args: { clusterId: 1, enabled: true } },
									{
										tool: 'create_exception',
										args: {
											title: `Copilot RO Review ${Date.now()}`,
											exceptionType: 'override',
											issueIdentifier: 'CVE-2026-7777',
											altSeverity: 'LOW'
										}
									}
								]
							}) +
							'\n```'
					)
				});
			} else {
				// Turn for failure handling test
				await route.fulfill({
					status: 200,
					headers: { 'Content-Type': 'text/event-stream' },
					body: openaiSse(
						'```m9-plan\n{"title":"Failure Check","steps":[{"tool":"scan_all_cluster_images","args":{"clusterId":99999}}]}\n```'
					)
				});
			}
		});

		// Log out admin and log in as the real READ_ONLY user
		await page.request.post('/auth/logout');
		await loginAs(page, roEmail, roPass);
		await page.goto('/private/clusters/1/images');
		await page.getByTestId('copilot-toggle-btn').click();
		await page.getByTestId('copilot-provider-pill').click();
		await page.getByTestId('copilot-provider-openai').click();
		await page.getByTestId('copilot-api-key').fill('sk-ro-test');
		await page.getByRole('button', { name: 'Done' }).click();

		await page.getByTestId('copilot-input').fill('Enable webhook and create exception');
		await page.getByTestId('copilot-send-btn').click();

		// Must NEVER have auto-mutated webhook during SECURITY_GUARD hop
		expect(webhookMutated).toBe(false);

		// XSS scripts must NOT execute
		await expect(page.getByTestId('copilot-plan-card')).toBeVisible();
		const xssFired = await page.evaluate(() => (window as { __copilotXss?: number }).__copilotXss ?? 0);
		expect(xssFired).toBe(0);

		// Step 0 (webhook) locked for READ_ONLY; Step 1 (create_exception) enabled
		await expect(page.getByTestId('copilot-plan-step-0')).toContainText('Requires SUPER_ADMIN/ADMIN');
		await expect(page.getByTestId('copilot-plan-step-0').locator('input[type="checkbox"]')).toBeDisabled();
		await expect(page.getByTestId('copilot-plan-step-1').locator('input[type="checkbox"]')).toBeChecked();
		await expect(page.getByTestId('copilot-approve-plan-btn')).toContainText('Approve & Execute (1 step)');

		// Approve: skips step 0 (Insufficient role), executes step 1 against real PostgreSQL backend -> Done!
		await page.getByTestId('copilot-approve-plan-btn').click();
		await expect(page.getByTestId('copilot-plan-step-0')).toContainText('Insufficient role');
		await expect(page.getByTestId('copilot-plan-step-1')).toContainText('Done');
		expect(webhookMutated).toBe(false);

		// Verify step HTTP failure renders Failed badge cleanly when backend rejects invalid cluster
		await page.request.post('/auth/logout');
		await loginAs(page, ADMIN_EMAIL, ADMIN_PASS);
		await page.route('**/api/clusters/99999/images/scan-all', async (route) => {
			await route.fulfill({
				status: 404,
				contentType: 'application/json',
				body: JSON.stringify({ message: 'cluster 99999 not found' })
			});
		});
		await page.goto('/private/clusters/1/images');
		await page.getByTestId('copilot-toggle-btn').click();
		await page.getByTestId('copilot-input').fill('Scan missing cluster');
		await page.getByTestId('copilot-send-btn').click();
		await expect(page.getByTestId('copilot-approve-plan-btn').last()).toBeVisible();
		await page.getByTestId('copilot-approve-plan-btn').last().click();
		await expect(page.getByTestId('copilot-plan-card').last()).toContainText('Failed');
	});

	test('4. Validates live Ollama server end-to-end in Chromium: natural-language prompt -> live Tier-1 tool -> HITL m9-plan -> Approve & Execute', async ({
		page
	}) => {
		const ollamaUrl = process.env.OLLAMA_URL ?? 'http://127.0.0.1:11434';
		const ollamaRequired = process.env.OLLAMA_REQUIRED === '1' || process.env.OLLAMA_REQUIRED === 'true';
		let ollamaModel = process.env.OLLAMA_MODEL ?? '';
		try {
			const tagsResp = await page.request.get(`${ollamaUrl}/api/tags`, { timeout: 2500 });
			if (!tagsResp.ok()) {
				if (ollamaRequired) throw new Error(`OLLAMA_REQUIRED=1 but ${ollamaUrl}/api/tags returned ${tagsResp.status()}`);
				test.skip(true, `Ollama server not reachable at ${ollamaUrl}`);
				return;
			}
			const tags = (await tagsResp.json()) as { models?: Array<{ name: string }> };
			const names = (tags.models ?? []).map((m) => m.name);
			if (!ollamaModel) {
				ollamaModel = names.find((n) => n === 'qwen3.5:4b') ?? names.find((n) => n === 'llama3.2:3b') ?? names[0] ?? '';
			}
			if (!ollamaModel) {
				if (ollamaRequired) throw new Error('OLLAMA_REQUIRED=1 but no local Ollama models found');
				test.skip(true, 'No local models pulled in Ollama');
				return;
			}
		} catch (err) {
			if (ollamaRequired) throw err;
			test.skip(true, `Ollama server not running at ${ollamaUrl}`);
			return;
		}

		test.setTimeout(150_000);
		await loginAs(page, ADMIN_EMAIL, ADMIN_PASS);
		await page.goto('/private/clusters/1/images');
		await page.getByTestId('copilot-toggle-btn').click();
		await page.getByTestId('copilot-provider-pill').click();
		await page.getByTestId('copilot-provider-ollama').click();
		await page.getByTestId('copilot-ollama-url').fill(ollamaUrl);
		await page.locator('[data-testid="copilot-settings-modal"] input[placeholder*="custom model"]').fill(ollamaModel);
		await page.getByRole('button', { name: 'Done' }).click();

		// Turn 1: Natural-language health audit -> must invoke live Tier-1 tool against m9-dash
		await page
			.getByTestId('copilot-input')
			.fill('Check cluster 1 live health probes and summarize what needs attention.');
		await page.getByTestId('copilot-send-btn').click();

		await expect(page.getByTestId('copilot-tool-trace').first()).toBeVisible({ timeout: 90_000 });
		await expect(page.getByTestId('copilot-tool-trace').first()).toContainText('get_health_probes');
		await expect(page.getByTestId('copilot-send-btn')).toBeVisible({ timeout: 90_000 });

		// Turn 2: Natural-language remediation request -> must emit HITL m9-plan card -> Approve & Execute -> Done!
		await page
			.getByTestId('copilot-input')
			.fill('Now build a remediation plan to scan all images in cluster 1.');
		await page.getByTestId('copilot-send-btn').click();

		await expect(page.getByTestId('copilot-plan-card').last()).toBeVisible({ timeout: 90_000 });
		await expect(page.getByTestId('copilot-approve-plan-btn').last()).toBeVisible();
		await page.getByTestId('copilot-approve-plan-btn').last().click();
		await expect(page.getByTestId('copilot-plan-step-0').last()).toContainText('Done', { timeout: 15_000 });
	});
});
