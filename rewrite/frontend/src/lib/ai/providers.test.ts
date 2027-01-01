import { describe, expect, it } from 'vitest';
import {
	buildProviderRequest,
	createDefaultProviderConfig,
	extractSseDelta,
	PROVIDER_CATALOG
} from './providers';

describe('AI Copilot 6-provider browser adapters', () => {
	it('defaults to localStorage key persistence and exposes all 6 providers', () => {
		const cfg = createDefaultProviderConfig();
		expect(cfg.rememberKeys).toBe(true);
		expect(Object.keys(PROVIDER_CATALOG)).toEqual([
			'webllm',
			'openrouter',
			'ollama',
			'gemini',
			'anthropic',
			'openai'
		]);
		expect(PROVIDER_CATALOG.openrouter.defaultModel).toBe('openrouter/free');
		expect(PROVIDER_CATALOG.webllm.presets.some((p) => p.id.includes('Qwen3.5-4B'))).toBe(true);
		expect(PROVIDER_CATALOG.webllm.presets.some((p) => p.id.includes('Qwen3.5-9B'))).toBe(true);
	});

	it('builds correct browser-direct requests for OpenRouter, Ollama, Gemini, Anthropic, and OpenAI', () => {
		const base = createDefaultProviderConfig();
		const msgs = [
			{ role: 'system' as const, content: 'sys' },
			{ role: 'user' as const, content: 'hello' }
		];

		const orReq = buildProviderRequest({ ...base, provider: 'openrouter', model: 'openrouter/free', apiKey: 'sk-or-test' }, msgs);
		expect(orReq.url).toBe('https://openrouter.ai/api/v1/chat/completions');
		expect((orReq.init.headers as Record<string, string>).Authorization).toBe('Bearer sk-or-test');

		const olReq = buildProviderRequest({ ...base, provider: 'ollama', model: 'qwen3.5:4b', baseUrl: 'http://localhost:11434' }, msgs);
		expect(olReq.url).toBe('http://localhost:11434/v1/chat/completions');

		const gemReq = buildProviderRequest({ ...base, provider: 'gemini', model: 'gemini-2.5-flash', apiKey: 'AIza-test' }, msgs);
		expect(gemReq.url).toContain('generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse');
		expect((gemReq.init.headers as Record<string, string>)['x-goog-api-key']).toBe('AIza-test');

		const antReq = buildProviderRequest({ ...base, provider: 'anthropic', model: 'claude-sonnet-4-5', apiKey: 'sk-ant-test' }, msgs);
		expect(antReq.url).toBe('https://api.anthropic.com/v1/messages');
		expect((antReq.init.headers as Record<string, string>)['anthropic-dangerous-direct-browser-access']).toBe('true');

		const oaiReq = buildProviderRequest({ ...base, provider: 'openai', model: 'gpt-4.1-mini', apiKey: 'sk-oai-test' }, msgs);
		expect(oaiReq.url).toBe('https://api.openai.com/v1/chat/completions');
	});

	it('parses SSE deltas across OpenAI/OpenRouter/Ollama, Gemini, and Anthropic formats', () => {
		expect(extractSseDelta('openrouter', '{"choices":[{"delta":{"content":"hi"}}]}')).toBe('hi');
		expect(extractSseDelta('ollama', '{"choices":[{"delta":{"content":" local"}}]}')).toBe(' local');
		expect(extractSseDelta('gemini', '{"candidates":[{"content":{"parts":[{"text":"gem"}]}}]}')).toBe('gem');
		expect(extractSseDelta('anthropic', '{"type":"content_block_delta","delta":{"text":"claude"}}')).toBe('claude');
	});
});
