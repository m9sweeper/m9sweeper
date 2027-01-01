import { afterEach, describe, expect, it, vi } from 'vitest';
import {
	buildProviderRequest,
	createDefaultProviderConfig,
	extractSseDelta,
	extractSseThinking,
	fetchOllamaModels,
	fetchOpenRouterFreeModels,
	PROVIDER_CATALOG,
	streamChatCompletion
} from './providers';

function makeSseResponse(chunks: string[], status = 200): Response {
	const encoder = new TextEncoder();
	const stream = new ReadableStream<Uint8Array>({
		start(controller) {
			for (const chunk of chunks) {
				controller.enqueue(encoder.encode(chunk));
			}
			controller.close();
		}
	});
	return new Response(stream, {
		status,
		headers: { 'Content-Type': 'text/event-stream' }
	});
}

describe('AI Copilot 6-provider browser adapters & SSE streaming', () => {
	afterEach(() => {
		vi.unstubAllGlobals();
	});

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

	it('builds correct browser-direct requests and rejects missing API keys for cloud providers', () => {
		const base = createDefaultProviderConfig();
		const msgs = [
			{ role: 'system' as const, content: 'sys' },
			{ role: 'user' as const, content: 'hello' }
		];

		for (const pid of ['openrouter', 'openai', 'gemini', 'anthropic'] as const) {
			expect(() => buildProviderRequest({ ...base, provider: pid, apiKey: '  ' }, msgs)).toThrow(/API key required/i);
		}

		const orReq = buildProviderRequest({ ...base, provider: 'openrouter', model: 'openrouter/free', apiKey: 'sk-or-test' }, msgs);
		expect(orReq.url).toBe('https://openrouter.ai/api/v1/chat/completions');
		expect((orReq.init.headers as Record<string, string>).Authorization).toBe('Bearer sk-or-test');

		const olReq = buildProviderRequest({ ...base, provider: 'ollama', model: 'qwen3.5:4b', baseUrl: 'http://localhost:11434/' }, msgs);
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

	it('parses SSE content & thinking deltas across OpenAI/OpenRouter/Ollama, Gemini, and Anthropic formats', () => {
		expect(extractSseDelta('openrouter', '{"choices":[{"delta":{"content":"hi"}}]}')).toBe('hi');
		expect(extractSseDelta('ollama', '{"choices":[{"delta":{"content":" local"}}]}')).toBe(' local');
		expect(extractSseDelta('gemini', '{"candidates":[{"content":{"parts":[{"text":"gem"}]}}]}')).toBe('gem');
		expect(extractSseDelta('anthropic', '{"type":"content_block_delta","delta":{"text":"claude"}}')).toBe('claude');
		expect(extractSseDelta('anthropic', '{"type":"message_start"}')).toBe('');
		expect(extractSseDelta('openai', 'not-json')).toBe('');

		expect(extractSseThinking('ollama', '{"choices":[{"delta":{"reasoning":"thinking..."}}]}')).toBe('thinking...');
		expect(extractSseThinking('openrouter', '{"choices":[{"delta":{"reasoning_content":"step 1"}}]}')).toBe('step 1');
		expect(
			extractSseThinking('anthropic', '{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"plan"}}')
		).toBe('plan');
	});

	it('streams chunked SSE responses (including split lines, thinking callbacks, and final buffer flush)', async () => {
		// Chunk split mid-JSON and final line with NO trailing newline
		vi.stubGlobal(
			'fetch',
			vi.fn().mockResolvedValue(
				makeSseResponse([
					'data: {"choices":[{"delta":{"reasoning":"analyzing"}}]}\n\n',
					'data: {"choices":[{"del',
					'ta":{"content":"Hello "}}]}\n\n',
					'data: {"choices":[{"delta":{"content":"World"}}]}'
				])
			)
		);

		const tokens: string[] = [];
		const thoughts: string[] = [];
		const cfg = { ...createDefaultProviderConfig(), provider: 'ollama' as const, model: 'qwen3.5:4b' };
		const full = await streamChatCompletion(cfg, [{ role: 'user', content: 'hi' }], {
			onToken: (d) => tokens.push(d),
			onThinking: (t) => thoughts.push(t)
		});
		expect(full).toBe('Hello World');
		expect(tokens).toEqual(['Hello ', 'World']);
		expect(thoughts).toEqual(['analyzing']);
	});

	it('surfaces HTTP errors, Ollama CORS hint, AbortError cancellation, and missing WebGPU cleanly', async () => {
		const base = createDefaultProviderConfig();

		// HTTP 401
		vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('invalid api key', { status: 401 })));
		await expect(
			streamChatCompletion({ ...base, provider: 'openai', apiKey: 'sk-bad' }, [{ role: 'user', content: 'hi' }], {
				onToken: () => {}
			})
		).rejects.toThrow('OpenAI HTTP 401: invalid api key');

		// Ollama network failure -> actionable CORS guidance (after transient retry)
		vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new TypeError('Failed to fetch')));
		await expect(
			streamChatCompletion({ ...base, provider: 'ollama' }, [{ role: 'user', content: 'hi' }], { onToken: () => {} })
		).rejects.toThrow(/OLLAMA_ORIGINS/);

		// Ollama transient HTTP 500 runner-swap recovers automatically on retry
		vi.stubGlobal(
			'fetch',
			vi
				.fn()
				.mockResolvedValueOnce(new Response('{"error":{"message":"health resp timeout"}}', { status: 500 }))
				.mockResolvedValueOnce(makeSseResponse(['data: {"choices":[{"delta":{"content":"Recovered"}}]}\n\n']))
		);
		const recovered = await streamChatCompletion({ ...base, provider: 'ollama' }, [{ role: 'user', content: 'hi' }], {
			onToken: () => {}
		});
		expect(recovered).toBe('Recovered');

		// Pre-aborted signal
		vi.stubGlobal('fetch', vi.fn().mockResolvedValue(makeSseResponse(['data: {"choices":[{"delta":{"content":"x"}}]}\n\n'])));
		const ac = new AbortController();
		ac.abort();
		await expect(
			streamChatCompletion({ ...base, provider: 'ollama' }, [{ role: 'user', content: 'hi' }], {
				onToken: () => {},
				signal: ac.signal
			})
		).rejects.toThrow(/Aborted/);

		// WebLLM without WebGPU
		await expect(
			streamChatCompletion({ ...base, provider: 'webllm' }, [{ role: 'user', content: 'hi' }], { onToken: () => {} })
		).rejects.toThrow(/WebGPU is not available/);
	});

	it('discovers and deduplicates OpenRouter free models and local Ollama models', async () => {
		vi.stubGlobal(
			'fetch',
			vi.fn().mockResolvedValue(
				new Response(
					JSON.stringify({
						data: [
							{ id: 'openrouter/free', name: 'Auto Free', pricing: { prompt: '0', completion: '0' } },
							{ id: 'qwen/qwen3-coder:free', name: 'Qwen3 Coder' },
							{ id: 'openai/gpt-4.1', name: 'Paid Model', pricing: { prompt: '0.01', completion: '0.03' } },
							{ id: 'zero/cost-model', name: 'Zero Cost', pricing: { prompt: '0', completion: '0' } }
						]
					}),
					{ status: 200 }
				)
			)
		);
		const free = await fetchOpenRouterFreeModels();
		expect(free.map((m) => m.id)).toEqual(['openrouter/free', 'qwen/qwen3-coder:free', 'zero/cost-model']);

		vi.stubGlobal(
			'fetch',
			vi.fn().mockResolvedValue(new Response(JSON.stringify({ models: [{ name: 'qwen3.5:4b' }, { name: 'llama3.2:3b' }] }), { status: 200 }))
		);
		const local = await fetchOllamaModels('http://127.0.0.1:11434/');
		expect(local.map((m) => m.id)).toEqual(['qwen3.5:4b', 'llama3.2:3b']);
	});
});
