/**
 * 100% In-Browser LLM Provider Registry & Direct SSE/WebGPU Streaming Drivers.
 *
 * Supports 6 providers with zero backend proxy and zero runtime npm dependencies:
 * - WebLLM (lazy dynamic ESM WebGPU loader — 0 bytes fetched until selected)
 * - OpenRouter (defaults to `openrouter/free` with live `:free` discovery)
 * - Ollama (direct local OpenAI-compatible SSE + `/api/tags` model discovery)
 * - Google Gemini, Anthropic Claude, and OpenAI (direct browser SSE streaming)
 */
import type { AiProviderId, ChatMessage, ProviderConfig, StreamCallbacks } from './types';

export interface ProviderMeta {
	id: AiProviderId;
	label: string;
	shortLabel: string;
	needsApiKey: boolean;
	defaultModel: string;
	presets: Array<{ id: string; label: string }>;
	hint: string;
}

export const DEFAULT_WEBLLM_CDN = 'https://esm.run/@mlc-ai/web-llm@0.2.85';
export const DEFAULT_OLLAMA_URL = 'http://localhost:11434';

export const PROVIDER_CATALOG: Record<AiProviderId, ProviderMeta> = {
	webllm: {
		id: 'webllm',
		label: 'WebLLM (In-Browser WebGPU)',
		shortLabel: 'WebLLM',
		needsApiKey: false,
		defaultModel: 'Qwen3.5-4B-q4f16_1-MLC',
		presets: [
			{ id: 'Qwen3.5-4B-q4f16_1-MLC', label: 'Qwen3.5 4B (WebGPU · ~3.5 GB VRAM)' },
			{ id: 'Qwen3.5-9B-q4f16_1-MLC', label: 'Qwen3.5 9B (WebGPU · ~7 GB VRAM)' },
			{ id: 'Qwen3.5-2B-q4f16_1-MLC', label: 'Qwen3.5 2B (Lightweight · ~2 GB VRAM)' },
			{ id: 'Qwen3-4B-q4f16_1-MLC', label: 'Qwen3 4B (MLC fallback)' }
		],
		hint: '100% local in-browser WebGPU inference. Weights download once into browser cache; zero data leaves your machine.'
	},
	openrouter: {
		id: 'openrouter',
		label: 'OpenRouter (Free Tier Default)',
		shortLabel: 'OpenRouter',
		needsApiKey: true,
		defaultModel: 'openrouter/free',
		presets: [
			{ id: 'openrouter/free', label: 'openrouter/free (Auto Free Router)' },
			{ id: 'qwen/qwen3-coder:free', label: 'Qwen3 Coder (:free)' },
			{ id: 'meta-llama/llama-3.3-70b-instruct:free', label: 'Llama 3.3 70B (:free)' },
			{ id: 'google/gemma-3-27b-it:free', label: 'Gemma 3 27B (:free)' }
		],
		hint: 'Defaults to $0 free-tier models (openrouter/free). Click "Fetch Free Models" for the live :free roster.'
	},
	ollama: {
		id: 'ollama',
		label: 'Ollama (Local)',
		shortLabel: 'Ollama',
		needsApiKey: false,
		defaultModel: 'qwen3.5:4b',
		presets: [
			{ id: 'qwen3.5:4b', label: 'qwen3.5:4b' },
			{ id: 'qwen3.5:9b', label: 'qwen3.5:9b' },
			{ id: 'qwen3:8b', label: 'qwen3:8b' },
			{ id: 'llama3.2:3b', label: 'llama3.2:3b' }
		],
		hint: 'Connects directly to your local Ollama daemon. If accessed from a non-localhost origin, start Ollama with OLLAMA_ORIGINS="*".'
	},
	gemini: {
		id: 'gemini',
		label: 'Google Gemini',
		shortLabel: 'Gemini',
		needsApiKey: true,
		defaultModel: 'gemini-2.5-flash',
		presets: [
			{ id: 'gemini-2.5-flash', label: 'Gemini 2.5 Flash (Fast)' },
			{ id: 'gemini-2.5-pro', label: 'Gemini 2.5 Pro (Deep Reasoning)' }
		],
		hint: 'Direct browser SSE streaming to generativelanguage.googleapis.com with your Gemini API key.'
	},
	anthropic: {
		id: 'anthropic',
		label: 'Anthropic Claude',
		shortLabel: 'Anthropic',
		needsApiKey: true,
		defaultModel: 'claude-sonnet-4-5',
		presets: [
			{ id: 'claude-sonnet-4-5', label: 'Claude Sonnet 4.5' },
			{ id: 'claude-haiku-4-5', label: 'Claude Haiku 4.5 (Fast)' }
		],
		hint: 'Direct browser CORS streaming using anthropic-dangerous-direct-browser-access header.'
	},
	openai: {
		id: 'openai',
		label: 'OpenAI',
		shortLabel: 'OpenAI',
		needsApiKey: true,
		defaultModel: 'gpt-4.1-mini',
		presets: [
			{ id: 'gpt-4.1-mini', label: 'GPT-4.1 mini (Fast)' },
			{ id: 'gpt-4.1', label: 'GPT-4.1' }
		],
		hint: 'Direct browser SSE streaming to api.openai.com/v1/chat/completions.'
	}
};

export function hasWebGpuSupport(): boolean {
	return typeof navigator !== 'undefined' && 'gpu' in navigator;
}

export function createDefaultProviderConfig(): ProviderConfig {
	const defaultProvider: AiProviderId = hasWebGpuSupport() ? 'webllm' : 'openrouter';
	return {
		provider: defaultProvider,
		model: PROVIDER_CATALOG[defaultProvider].defaultModel,
		apiKey: '',
		baseUrl: DEFAULT_OLLAMA_URL,
		webllmCdnUrl: DEFAULT_WEBLLM_CDN,
		temperature: 0.2,
		rememberKeys: true
	};
}

// Lazily loaded WebLLM engine instance cached in browser memory
interface WebLlmEngineLike {
	chat: {
		completions: {
			create: (req: {
				messages: ChatMessage[];
				stream: boolean;
				temperature: number;
				max_tokens?: number;
			}) => Promise<AsyncIterable<{ choices?: Array<{ delta?: { content?: string } }> }>>;
		};
	};
	unload?: () => Promise<void>;
}

let cachedWebLlm: { model: string; engine: WebLlmEngineLike } | null = null;

export function getLoadedWebLlmModel(): string | null {
	return cachedWebLlm?.model ?? null;
}

export async function unloadWebLlmEngine(): Promise<void> {
	if (cachedWebLlm?.engine?.unload) {
		await cachedWebLlm.engine.unload();
	}
	cachedWebLlm = null;
}

async function getOrInitWebLlm(
	cfg: ProviderConfig,
	onProgress?: (text: string, progress?: number) => void
): Promise<WebLlmEngineLike> {
	if (!hasWebGpuSupport()) {
		throw new Error(
			'WebGPU is not available in this browser. Use Chrome/Edge/Brave with hardware acceleration, or switch to OpenRouter (Free) / Ollama.'
		);
	}
	if (cachedWebLlm && cachedWebLlm.model === cfg.model) {
		return cachedWebLlm.engine;
	}
	await unloadWebLlmEngine();
	onProgress?.(`Loading WebLLM runtime from ${cfg.webllmCdnUrl}...`, 0.02);

	const mod = (await import(/* @vite-ignore */ cfg.webllmCdnUrl)) as {
		CreateMLCEngine: (
			modelId: string,
			opts?: { initProgressCallback?: (r: { text: string; progress?: number }) => void }
		) => Promise<WebLlmEngineLike>;
	};
	if (typeof mod?.CreateMLCEngine !== 'function') {
		throw new Error('Failed to load CreateMLCEngine from WebLLM ESM module.');
	}

	const engine = await mod.CreateMLCEngine(cfg.model, {
		initProgressCallback: (report) => {
			onProgress?.(report.text, report.progress);
		}
	});
	cachedWebLlm = { model: cfg.model, engine };
	return engine;
}

async function readSseStream(
	resp: Response,
	onData: (payload: string) => void,
	signal?: AbortSignal
): Promise<void> {
	const reader = resp.body?.getReader();
	if (!reader) {
		throw new Error('Streaming response body unavailable');
	}
	const decoder = new TextDecoder();
	let buffer = '';
	try {
		while (true) {
			if (signal?.aborted) {
				await reader.cancel();
				throw new DOMException('Aborted', 'AbortError');
			}
			const { value, done } = await reader.read();
			if (done) break;
			buffer += decoder.decode(value, { stream: true });
			const lines = buffer.split(/\r?\n/);
			buffer = lines.pop() ?? '';
			for (const rawLine of lines) {
				const line = rawLine.trim();
				if (!line.startsWith('data:')) continue;
				const data = line.slice(5).trim();
				if (!data || data === '[DONE]') continue;
				onData(data);
			}
		}
		// Flush any final SSE data line that arrived without a trailing newline
		buffer += decoder.decode();
		for (const rawLine of buffer.split(/\r?\n/)) {
			const line = rawLine.trim();
			if (!line.startsWith('data:')) continue;
			const data = line.slice(5).trim();
			if (!data || data === '[DONE]') continue;
			onData(data);
		}
	} finally {
		reader.releaseLock();
	}
}

export function buildProviderRequest(
	cfg: ProviderConfig,
	messages: ChatMessage[]
): { url: string; init: RequestInit } {
	if (cfg.provider === 'openrouter') {
		if (!cfg.apiKey.trim()) {
			throw new Error('OpenRouter API key required (free keys available at openrouter.ai/keys).');
		}
		return {
			url: 'https://openrouter.ai/api/v1/chat/completions',
			init: {
				method: 'POST',
				headers: {
					'Content-Type': 'application/json',
					Authorization: `Bearer ${cfg.apiKey.trim()}`,
					'HTTP-Referer': typeof window !== 'undefined' ? window.location.origin : 'https://m9sweeper.io',
					'X-Title': 'm9sweeper v2 AI Copilot'
				},
				body: JSON.stringify({
					model: cfg.model || 'openrouter/free',
					messages,
					temperature: cfg.temperature,
					max_tokens: 2048,
					stream: true
				})
			}
		};
	}

	if (cfg.provider === 'openai') {
		if (!cfg.apiKey.trim()) {
			throw new Error('OpenAI API key required.');
		}
		return {
			url: 'https://api.openai.com/v1/chat/completions',
			init: {
				method: 'POST',
				headers: {
					'Content-Type': 'application/json',
					Authorization: `Bearer ${cfg.apiKey.trim()}`
				},
				body: JSON.stringify({
					model: cfg.model || 'gpt-4.1-mini',
					messages,
					temperature: cfg.temperature,
					max_tokens: 2048,
					stream: true
				})
			}
		};
	}

	if (cfg.provider === 'ollama') {
		const base = (cfg.baseUrl || DEFAULT_OLLAMA_URL).replace(/\/+$/, '');
		return {
			url: `${base}/v1/chat/completions`,
			init: {
				method: 'POST',
				headers: { 'Content-Type': 'application/json' },
				body: JSON.stringify({
					model: cfg.model || 'qwen3.5:4b',
					messages,
					temperature: cfg.temperature,
					max_tokens: 2048,
					reasoning_effort: 'none',
					stream: true
				})
			}
		};
	}

	if (cfg.provider === 'gemini') {
		if (!cfg.apiKey.trim()) {
			throw new Error('Google Gemini API key required.');
		}
		const systemMsg = messages.find((m) => m.role === 'system')?.content;
		const contents = messages
			.filter((m) => m.role !== 'system')
			.map((m) => ({
				role: m.role === 'assistant' ? 'model' : 'user',
				parts: [{ text: m.content }]
			}));
		const model = encodeURIComponent(cfg.model || 'gemini-2.5-flash');
		return {
			url: `https://generativelanguage.googleapis.com/v1beta/models/${model}:streamGenerateContent?alt=sse`,
			init: {
				method: 'POST',
				headers: {
					'Content-Type': 'application/json',
					'x-goog-api-key': cfg.apiKey.trim()
				},
				body: JSON.stringify({
					...(systemMsg ? { system_instruction: { parts: [{ text: systemMsg }] } } : {}),
					contents,
					generationConfig: { temperature: cfg.temperature, maxOutputTokens: 2048 }
				})
			}
		};
	}

	if (cfg.provider === 'anthropic') {
		if (!cfg.apiKey.trim()) {
			throw new Error('Anthropic API key required.');
		}
		const systemMsg = messages.find((m) => m.role === 'system')?.content;
		const nonSystem = messages
			.filter((m) => m.role !== 'system')
			.map((m) => ({ role: m.role, content: m.content }));
		return {
			url: 'https://api.anthropic.com/v1/messages',
			init: {
				method: 'POST',
				headers: {
					'Content-Type': 'application/json',
					'x-api-key': cfg.apiKey.trim(),
					'anthropic-version': '2023-06-01',
					'anthropic-dangerous-direct-browser-access': 'true'
				},
				body: JSON.stringify({
					model: cfg.model || 'claude-sonnet-4-5',
					max_tokens: 2048,
					...(systemMsg ? { system: systemMsg } : {}),
					messages: nonSystem,
					temperature: cfg.temperature,
					stream: true
				})
			}
		};
	}

	throw new Error(`Unsupported HTTP provider: ${cfg.provider}`);
}

export function extractSseThinking(provider: AiProviderId, jsonPayload: string): string {
	try {
		const parsed = JSON.parse(jsonPayload) as Record<string, any>;
		if (provider === 'anthropic') {
			if (parsed.type === 'content_block_delta' && parsed.delta?.type === 'thinking_delta') {
				return parsed.delta?.thinking ?? '';
			}
			return '';
		}
		const delta = parsed.choices?.[0]?.delta;
		return delta?.reasoning ?? delta?.reasoning_content ?? '';
	} catch {
		return '';
	}
}

export function extractSseDelta(provider: AiProviderId, jsonPayload: string): string {
	try {
		const parsed = JSON.parse(jsonPayload) as Record<string, any>;
		if (provider === 'gemini') {
			return parsed.candidates?.[0]?.content?.parts?.[0]?.text ?? '';
		}
		if (provider === 'anthropic') {
			if (parsed.type === 'content_block_delta') {
				return parsed.delta?.text ?? '';
			}
			return '';
		}
		// OpenAI / OpenRouter / Ollama OpenAI-compatible format
		return parsed.choices?.[0]?.delta?.content ?? '';
	} catch {
		return '';
	}
}

export async function streamChatCompletion(
	cfg: ProviderConfig,
	messages: ChatMessage[],
	callbacks: StreamCallbacks
): Promise<string> {
	if (cfg.provider === 'webllm') {
		const engine = await getOrInitWebLlm(cfg, callbacks.onProgress);
		const stream = await engine.chat.completions.create({
			messages,
			stream: true,
			temperature: cfg.temperature,
			max_tokens: 2048
		});
		let full = '';
		for await (const chunk of stream) {
			if (callbacks.signal?.aborted) {
				throw new DOMException('Aborted', 'AbortError');
			}
			const delta = chunk.choices?.[0]?.delta?.content ?? '';
			if (delta) {
				full += delta;
				callbacks.onToken(delta);
			}
		}
		return full;
	}

	const { url, init } = buildProviderRequest(cfg, messages);
	let resp: Response | undefined;
	const maxAttempts = cfg.provider === 'ollama' ? 2 : 1;
	for (let attempt = 1; attempt <= maxAttempts; attempt++) {
		try {
			resp = await fetch(url, { ...init, signal: callbacks.signal });
		} catch (err) {
			if (callbacks.signal?.aborted) throw err;
			if (cfg.provider === 'ollama' && attempt < maxAttempts) {
				await new Promise((r) => setTimeout(r, 1500));
				continue;
			}
			if (cfg.provider === 'ollama') {
				throw new Error(
					`Could not reach Ollama at ${cfg.baseUrl}. Ensure Ollama is running and started with OLLAMA_ORIGINS="*" for browser CORS access.`
				);
			}
			throw err;
		}
		if (!resp.ok && cfg.provider === 'ollama' && resp.status >= 500 && attempt < maxAttempts) {
			await new Promise((r) => setTimeout(r, 1500));
			continue;
		}
		break;
	}

	if (!resp || !resp.ok) {
		const errText = resp ? await resp.text().catch(() => '') : '';
		throw new Error(`${PROVIDER_CATALOG[cfg.provider].shortLabel} HTTP ${resp?.status ?? 0}: ${errText.slice(0, 220)}`);
	}

	let full = '';
	await readSseStream(
		resp,
		(payload) => {
			const delta = extractSseDelta(cfg.provider, payload);
			if (delta) {
				full += delta;
				callbacks.onToken(delta);
				return;
			}
			const thinking = extractSseThinking(cfg.provider, payload);
			if (thinking) {
				callbacks.onThinking?.(thinking);
			}
		},
		callbacks.signal
	);
	return full;
}

export async function fetchOpenRouterFreeModels(): Promise<Array<{ id: string; label: string }>> {
	const resp = await fetch('https://openrouter.ai/api/v1/models');
	if (!resp.ok) {
		throw new Error(`OpenRouter model catalog failed (${resp.status})`);
	}
	const data = (await resp.json()) as {
		data?: Array<{ id: string; name?: string; pricing?: { prompt?: string; completion?: string } }>;
	};
	const free = (data.data ?? [])
		.filter(
			(m) =>
				m.id !== 'openrouter/free' &&
				(m.id.endsWith(':free') || (m.pricing?.prompt === '0' && m.pricing?.completion === '0'))
		)
		.slice(0, 40)
		.map((m) => ({ id: m.id, label: m.name ? `${m.name} (${m.id})` : m.id }));
	return [{ id: 'openrouter/free', label: 'openrouter/free (Auto Free Router)' }, ...free];
}

export async function fetchOllamaModels(baseUrl: string): Promise<Array<{ id: string; label: string }>> {
	const base = (baseUrl || DEFAULT_OLLAMA_URL).replace(/\/+$/, '');
	const resp = await fetch(`${base}/api/tags`);
	if (!resp.ok) {
		throw new Error(`Ollama /api/tags failed (${resp.status})`);
	}
	const data = (await resp.json()) as { models?: Array<{ name: string }> };
	return (data.models ?? []).map((m) => ({ id: m.name, label: m.name }));
}
