import { describe, expect, it, vi } from 'vitest';

vi.mock('../api/client', () => ({
	api: { get: vi.fn(), post: vi.fn(), put: vi.fn(), del: vi.fn() }
}));

import { createDefaultProviderConfig, fetchOllamaModels, streamChatCompletion } from './providers';
import { extractActionPlan, extractReadToolCall } from './planParser';
import { buildSystemPrompt } from './tools';

const OLLAMA_URL =
	(globalThis as { process?: { env?: Record<string, string | undefined> } }).process?.env?.OLLAMA_URL ??
	'http://127.0.0.1:11434';

describe('Live Ollama Server Prompt & HITL Tool Validation', () => {
	it('validates live Ollama streaming, Tier-1 m9-tool read call, and Tier-2 m9-plan generation', async () => {
		let models: Array<{ id: string; label: string }> = [];
		try {
			models = await fetchOllamaModels(OLLAMA_URL);
		} catch {
			// Skip gracefully in CI environments without local Ollama
			return;
		}
		if (models.length === 0) return;

		// Prefer qwen3.5:4b, then llama3.2:3b, then first available
		const preferred =
			models.find((m) => m.id === 'qwen3.5:4b')?.id ??
			models.find((m) => m.id === 'llama3.2:3b')?.id ??
			models[0].id;

		const cfg = {
			...createDefaultProviderConfig(),
			provider: 'ollama' as const,
			baseUrl: OLLAMA_URL,
			model: preferred,
			temperature: 0.1
		};

		const sys = buildSystemPrompt('default-cluster · images', 1, ['SUPER_ADMIN']);

		// 1. Validate Tier-1 read tool emission
		let hop1Tokens = 0;
		const hop1 = await streamChatCompletion(
			cfg,
			[
				{ role: 'system', content: sys },
				{
					role: 'user',
					content:
						'Check cluster 1 health probes right now. Reply ONLY with the m9-tool fenced block calling get_health_probes with clusterId 1.'
				}
			],
			{ onToken: () => hop1Tokens++ }
		);
		expect(hop1Tokens).toBeGreaterThan(0);
		const toolCall = extractReadToolCall(hop1);
		expect(toolCall).not.toBeNull();
		expect(toolCall?.tool).toBe('get_health_probes');

		// 2. Feed realistic TOOL_RESULT back and validate Tier-2 Human-in-the-Loop Action Plan emission
		const hop2 = await streamChatCompletion(
			cfg,
			[
				{ role: 'system', content: sys },
				{
					role: 'user',
					content:
						'Check cluster 1 health probes right now and then propose a remediation plan to scan all images in cluster 1.'
				},
				{ role: 'assistant', content: hop1 },
				{
					role: 'user',
					content:
						'TOOL_RESULT (get_health_probes):\n{"clusterId":1,"admissionWebhook":{"enforced":false},"trawler":{"queuedJobs":0,"lastScanAt":null},"gatekeeper":{"installed":false}}\nNow reply ONLY with an m9-plan fenced block using scan_all_cluster_images for clusterId 1.'
				}
			],
			{ onToken: () => {} }
		);
		const plan = extractActionPlan(hop2, ['SUPER_ADMIN']);
		expect(plan).not.toBeNull();
		expect(plan?.steps.some((s) => s.tool === 'scan_all_cluster_images')).toBe(true);
		expect(plan?.status).toBe('awaiting_approval');
	}, 90_000);
});
