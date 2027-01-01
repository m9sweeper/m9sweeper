<script lang="ts">
	import Modal from './Modal.svelte';
	import {
		fetchOllamaModels,
		fetchOpenRouterFreeModels,
		getLoadedWebLlmModel,
		hasWebGpuSupport,
		PROVIDER_CATALOG,
		streamChatCompletion
	} from '../ai/providers';
	import type { AiProviderId } from '../ai/types';
	import { copilot } from '../stores/copilot.svelte';
	import { toast } from '../stores/toast.svelte';

	const PROVIDER_ORDER: AiProviderId[] = ['webllm', 'openrouter', 'ollama', 'gemini', 'anthropic', 'openai'];

	let dynamicModels = $state<Array<{ id: string; label: string }>>([]);
	let loadingModels = $state(false);
	let testing = $state(false);
	let testResult = $state<string | null>(null);

	let activeMeta = $derived(PROVIDER_CATALOG[copilot.config.provider]);
	let webGpuReady = $derived(hasWebGpuSupport());
	let modelOptions = $derived(dynamicModels.length > 0 ? dynamicModels : activeMeta.presets);

	function switchProvider(id: AiProviderId) {
		dynamicModels = [];
		testResult = null;
		copilot.selectProvider(id);
	}

	async function refreshModels() {
		loadingModels = true;
		testResult = null;
		try {
			if (copilot.config.provider === 'openrouter') {
				dynamicModels = await fetchOpenRouterFreeModels();
				toast.push('success', `Loaded ${dynamicModels.length} free OpenRouter models`);
			} else if (copilot.config.provider === 'ollama') {
				dynamicModels = await fetchOllamaModels(copilot.config.baseUrl);
				if (dynamicModels.length > 0 && !dynamicModels.some((m) => m.id === copilot.config.model)) {
					copilot.updateConfig({ model: dynamicModels[0].id });
				}
				toast.push('success', `Detected ${dynamicModels.length} local Ollama model(s)`);
			}
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Model discovery failed');
		} finally {
			loadingModels = false;
		}
	}

	async function testConnection() {
		testing = true;
		testResult = null;
		try {
			const reply = await streamChatCompletion(
				copilot.config,
				[{ role: 'user', content: 'Reply with OK only.' }],
				{ onToken: () => {} }
			);
			testResult = `Connected: "${reply.trim().slice(0, 60)}"`;
		} catch (err) {
			testResult = `Error: ${err instanceof Error ? err.message : String(err)}`;
		} finally {
			testing = false;
		}
	}
</script>

<Modal
	open={copilot.settingsOpen}
	title="AI Copilot Provider Settings (100% In-Browser)"
	onclose={() => copilot.setSettingsOpen(false)}
>
	<div class="space-y-4 text-xs" data-testid="copilot-settings-modal">
		<!-- Provider Selector Pills -->
		<div class="flex flex-wrap gap-1.5">
			{#each PROVIDER_ORDER as pid}
				<button
					type="button"
					class="btn btn-xs {copilot.config.provider === pid ? 'btn-primary' : 'btn-outline border-base-300'}"
					data-testid={`copilot-provider-${pid}`}
					onclick={() => switchProvider(pid)}
				>
					{PROVIDER_CATALOG[pid].shortLabel}
				</button>
			{/each}
		</div>

		<div class="p-3 rounded-lg bg-base-200/70 space-y-1">
			<div class="font-bold">{activeMeta.label}</div>
			<p class="opacity-75">{activeMeta.hint}</p>
			{#if copilot.config.provider === 'webllm'}
				<div class="flex items-center gap-2 pt-1">
					<span class="badge badge-xs {webGpuReady ? 'badge-success badge-soft' : 'badge-error badge-soft'}">
						{webGpuReady ? 'WebGPU Available' : 'WebGPU Unavailable'}
					</span>
					{#if getLoadedWebLlmModel()}
						<span class="badge badge-xs badge-info badge-soft">Loaded: {getLoadedWebLlmModel()}</span>
						<button type="button" class="btn btn-ghost btn-xs text-error" onclick={() => copilot.unloadWebLlm()}>
							Unload GPU
						</button>
					{/if}
				</div>
			{/if}
		</div>

		<!-- Model Preset & Custom Model ID -->
		<div class="space-y-2">
			<div class="flex items-center justify-between">
				<span class="font-semibold">Model</span>
				{#if copilot.config.provider === 'openrouter' || copilot.config.provider === 'ollama'}
					<button
						type="button"
						class="btn btn-ghost btn-xs"
						data-testid="copilot-refresh-models-btn"
						disabled={loadingModels}
						onclick={refreshModels}
					>
						{loadingModels
							? 'Loading...'
							: copilot.config.provider === 'openrouter'
								? 'Fetch Free Models'
								: 'Detect Local Models'}
					</button>
				{/if}
			</div>
			<select
				class="select select-bordered select-sm w-full"
				value={copilot.config.model}
				onchange={(e) => copilot.updateConfig({ model: (e.currentTarget as HTMLSelectElement).value })}
			>
				{#each modelOptions as m}
					<option value={m.id}>{m.label}</option>
				{/each}
				{#if !modelOptions.some((m) => m.id === copilot.config.model)}
					<option value={copilot.config.model}>{copilot.config.model} (custom)</option>
				{/if}
			</select>
			<input
				class="input input-bordered input-xs w-full font-mono"
				placeholder="Or type any custom model ID..."
				value={copilot.config.model}
				oninput={(e) => copilot.updateConfig({ model: (e.currentTarget as HTMLInputElement).value })}
			/>
		</div>

		<!-- Provider-Specific Endpoint / Key -->
		{#if copilot.config.provider === 'ollama'}
			<label class="form-control">
				<span class="label-text text-xs font-semibold">Ollama Base URL</span>
				<input
					class="input input-bordered input-sm font-mono"
					data-testid="copilot-ollama-url"
					value={copilot.config.baseUrl}
					oninput={(e) => copilot.updateConfig({ baseUrl: (e.currentTarget as HTMLInputElement).value })}
				/>
			</label>
		{:else if copilot.config.provider === 'webllm'}
			<label class="form-control">
				<span class="label-text text-xs font-semibold">WebLLM ESM Module URL (CDN or Air-Gapped Mirror)</span>
				<input
					class="input input-bordered input-xs font-mono"
					value={copilot.config.webllmCdnUrl}
					oninput={(e) => copilot.updateConfig({ webllmCdnUrl: (e.currentTarget as HTMLInputElement).value })}
				/>
			</label>
		{/if}

		{#if activeMeta.needsApiKey}
			<label class="form-control">
				<span class="label-text text-xs font-semibold">{activeMeta.shortLabel} API Key (Stored in Browser LocalStorage)</span>
				<input
					type="password"
					class="input input-bordered input-sm font-mono"
					data-testid="copilot-api-key"
					placeholder={`Enter ${activeMeta.shortLabel} API key...`}
					value={copilot.config.apiKey}
					oninput={(e) => copilot.updateConfig({ apiKey: (e.currentTarget as HTMLInputElement).value })}
				/>
			</label>
		{/if}

		<div class="grid grid-cols-2 gap-3 items-center">
			<label class="form-control">
				<span class="label-text text-xs font-semibold">Temperature ({copilot.config.temperature.toFixed(1)})</span>
				<input
					type="range"
					min="0"
					max="1"
					step="0.1"
					class="range range-xs range-primary"
					value={copilot.config.temperature}
					oninput={(e) => copilot.updateConfig({ temperature: Number((e.currentTarget as HTMLInputElement).value) })}
				/>
			</label>
			<label class="label cursor-pointer justify-start gap-2 pt-3">
				<input
					type="checkbox"
					class="checkbox checkbox-xs checkbox-primary"
					data-testid="copilot-remember-keys"
					checked={copilot.config.rememberKeys}
					onchange={(e) => copilot.updateConfig({ rememberKeys: (e.currentTarget as HTMLInputElement).checked })}
				/>
				<span class="label-text text-xs">Save keys in localStorage</span>
			</label>
		</div>

		{#if testResult}
			<div
				class="p-2.5 rounded-lg text-[11px] font-mono {testResult.startsWith('Error') ? 'bg-error/10 text-error' : 'bg-success/10 text-success'}"
				data-testid="copilot-test-result"
			>
				{testResult}
			</div>
		{/if}

		<div class="flex items-center justify-between pt-2 border-t border-base-200">
			<button
				type="button"
				class="btn btn-outline btn-xs"
				data-testid="copilot-test-connection-btn"
				disabled={testing}
				onclick={testConnection}
			>
				{testing ? 'Testing...' : 'Test Connection'}
			</button>
			<button type="button" class="btn btn-primary btn-xs" onclick={() => copilot.setSettingsOpen(false)}>
				Done
			</button>
		</div>
	</div>
</Modal>
