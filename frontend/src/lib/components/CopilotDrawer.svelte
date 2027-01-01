<script lang="ts">
	import Icon from './Icon.svelte';
	import CopilotPlanCard from './CopilotPlanCard.svelte';
	import CopilotSettingsModal from './CopilotSettingsModal.svelte';
	import { PROVIDER_CATALOG } from '../ai/providers';
	import { renderSafeMarkdown } from '../ai/planParser';
	import { copilot } from '../stores/copilot.svelte';

	let scrollHost: HTMLDivElement | undefined = $state();
	let resizing = $state(false);

	let providerLabel = $derived(
		`${PROVIDER_CATALOG[copilot.config.provider].shortLabel} · ${copilot.config.model.split('/').pop()}`
	);

	let quickPrompts = $derived.by(() => {
		const cid = copilot.routeContext.clusterId ?? 1;
		return [
			`Audit cluster #${cid} RBAC, PSA restricted posture, and critical risks.`,
			`Where is openssl < 3.0.15 running across clusters?`,
			`Check cluster #${cid} live health probes and tell me what needs attention.`,
			`Summarize recent Falco alerts in cluster #${cid} and suggest noise-reduction rules.`
		];
	});

	$effect(() => {
		const _len = copilot.turns.length;
		const _last = copilot.turns[_len - 1]?.content;
		void _len;
		void _last;
		if (scrollHost) {
			scrollHost.scrollTop = scrollHost.scrollHeight;
		}
	});

	function startResize(e: PointerEvent) {
		resizing = true;
		const startX = e.clientX;
		const startW = copilot.width;

		function onMove(ev: PointerEvent) {
			const delta = startX - ev.clientX;
			copilot.setWidth(startW + delta);
		}
		function onUp() {
			resizing = false;
			window.removeEventListener('pointermove', onMove);
			window.removeEventListener('pointerup', onUp);
		}
		window.addEventListener('pointermove', onMove);
		window.addEventListener('pointerup', onUp);
	}

	function handleSubmit(e: Event) {
		e.preventDefault();
		void copilot.sendPrompt();
	}

	function handleKeydown(e: KeyboardEvent) {
		if (e.key === 'Enter' && !e.shiftKey) {
			e.preventDefault();
			void copilot.sendPrompt();
		}
	}
</script>

<CopilotSettingsModal />

{#if copilot.open}
	<aside
		class="fixed xl:sticky top-0 right-0 z-40 h-screen bg-base-100 border-l border-base-300/90 shadow-xl xl:shadow-none flex flex-col shrink-0 max-w-[95vw]"
		style={`width: ${copilot.width}px`}
		data-testid="copilot-drawer"
	>
		<!-- Left Resize Handle -->
		<div
			role="separator"
			aria-orientation="vertical"
			aria-label="Resize AI Copilot drawer"
			class="hidden xl:block absolute inset-y-0 -left-1 w-2 cursor-col-resize hover:bg-primary/20 transition-colors {resizing ? 'bg-primary/30' : ''}"
			onpointerdown={startResize}
		></div>

		<!-- Drawer Header -->
		<div class="px-4 py-3 border-b border-base-300/80 space-y-2 shrink-0">
			<div class="flex items-center justify-between gap-2">
				<div class="flex items-center gap-2 font-extrabold text-sm tracking-tight">
					<span class="w-7 h-7 rounded-lg bg-primary/10 text-primary flex items-center justify-center">
						<Icon name="sparkle" class="w-4 h-4" />
					</span>
					<span>AI Copilot</span>
				</div>
				<div class="flex items-center gap-1">
					{#if copilot.turns.length > 0}
						<button
							type="button"
							class="btn btn-ghost btn-xs"
							title="Clear conversation"
							data-testid="copilot-clear-btn"
							onclick={() => copilot.clearConversation()}
						>
							Clear
						</button>
					{/if}
					<button
						type="button"
						class="btn btn-ghost btn-xs btn-square"
						title="Close AI Copilot"
						data-testid="copilot-close-btn"
						onclick={() => copilot.setOpen(false)}
					>
						<Icon name="panel-right" class="w-4 h-4" />
					</button>
				</div>
			</div>

			<div class="flex flex-wrap items-center justify-between gap-1.5">
				<button
					type="button"
					class="badge badge-sm badge-outline gap-1.5 cursor-pointer hover:border-primary max-w-[65%] truncate"
					data-testid="copilot-provider-pill"
					onclick={() => copilot.setSettingsOpen(true)}
				>
					<span class="w-1.5 h-1.5 rounded-full bg-success shrink-0"></span>
					<span class="truncate">{providerLabel}</span>
					<Icon name="settings" class="w-3 h-3 opacity-70 shrink-0" />
				</button>
				<span class="badge badge-xs badge-ghost truncate max-w-[33%]" data-testid="copilot-context-chip">
					{copilot.routeContext.label}
				</span>
			</div>
		</div>

		<!-- WebLLM Download / Init Progress -->
		{#if copilot.webllmProgress}
			<div class="px-4 py-2 bg-primary/5 border-b border-primary/20 text-[11px] space-y-1 shrink-0">
				<div class="flex items-center justify-between gap-2">
					<span class="font-medium truncate">{copilot.webllmProgress.text}</span>
					{#if typeof copilot.webllmProgress.progress === 'number'}
						<span class="font-mono">{Math.round(copilot.webllmProgress.progress * 100)}%</span>
					{/if}
				</div>
				{#if typeof copilot.webllmProgress.progress === 'number'}
					<progress class="progress progress-primary w-full h-1.5" value={copilot.webllmProgress.progress * 100} max="100"></progress>
				{/if}
			</div>
		{/if}

		<!-- Conversation Thread -->
		<div bind:this={scrollHost} class="flex-1 overflow-y-auto p-4 space-y-4">
			{#if copilot.turns.length === 0}
				<div class="space-y-4 py-4">
					<div class="space-y-1">
						<h3 class="font-bold text-sm">In-Browser Security Analysis & HITL Automation</h3>
						<p class="text-xs opacity-70 leading-relaxed">
							Inspect live cluster posture, CVEs, Falco events, or Gatekeeper rules. Any mutating action builds an explicit <strong>Approval Plan</strong> before executing under your RBAC role.
						</p>
					</div>
					<div class="space-y-1.5">
						<div class="text-[10px] font-bold uppercase tracking-wider opacity-55">Quick Prompts</div>
						{#each quickPrompts as qp, idx}
							<button
								type="button"
								class="w-full text-left text-xs p-2.5 rounded-lg border border-base-300/80 bg-base-200/40 hover:bg-primary/5 hover:border-primary/40 transition-colors"
								data-testid={`copilot-quick-prompt-${idx}`}
								onclick={() => copilot.sendPrompt(qp)}
							>
								{qp}
							</button>
						{/each}
					</div>
				</div>
			{/if}

			{#each copilot.turns as turn (turn.id)}
				{#if turn.role === 'user'}
					<div class="flex justify-end">
						<div class="max-w-[85%] rounded-2xl rounded-tr-sm bg-primary text-primary-content px-3.5 py-2.5 text-xs space-y-1">
							<p class="whitespace-pre-wrap leading-relaxed">{turn.content}</p>
							<div class="text-[10px] opacity-70 text-right">{turn.timestamp}</div>
						</div>
					</div>
				{:else}
					<div class="space-y-2.5" data-testid="copilot-assistant-turn">
						{#if turn.toolTrace && turn.toolTrace.length > 0}
							<details class="rounded-lg border border-base-300 bg-base-200/50 px-3 py-2 text-xs" data-testid="copilot-tool-trace">
								<summary class="cursor-pointer font-semibold text-[11px] flex items-center gap-1.5">
									<Icon name="check" class="w-3.5 h-3.5 text-success shrink-0" />
									Read-Only Analysis ({turn.toolTrace.length} {turn.toolTrace.length === 1 ? 'tool' : 'tools'}: {turn.toolTrace.map((t) => t.tool).join(', ')})
								</summary>
								<div class="mt-2 space-y-1.5 font-mono text-[10px] opacity-80">
									{#each turn.toolTrace as tr}
										<div class="p-1.5 rounded bg-base-100 border border-base-300/70">
											<span class="font-bold {tr.ok ? 'text-success' : 'text-error'}">{tr.tool}</span>
											({JSON.stringify(tr.args)}) → {tr.summary}
										</div>
									{/each}
								</div>
							</details>
						{/if}

						{#if turn.error}
							<div class="alert alert-error text-xs py-2.5 px-3" data-testid="copilot-error-alert">
								<span>{turn.error}</span>
							</div>
						{:else if turn.content}
							<div class="rounded-2xl rounded-tl-sm border border-base-300/80 bg-base-200/35 px-3.5 py-2.5 text-xs space-y-1">
								<!-- eslint-disable-next-line svelte/no-at-html-tags -->
								{@html renderSafeMarkdown(turn.content)}
								{#if turn.streaming}
									<span class="inline-block w-1.5 h-3 bg-primary animate-pulse align-middle ml-0.5"></span>
								{/if}
							</div>
						{/if}

						{#if turn.plan}
							<CopilotPlanCard turnId={turn.id} plan={turn.plan} />
						{/if}
					</div>
				{/if}
			{/each}
		</div>

		<!-- Bottom Composer -->
		<form class="p-3 border-t border-base-300/80 bg-base-100 space-y-2 shrink-0" onsubmit={handleSubmit}>
			<div class="flex items-end gap-2">
				<textarea
					rows="2"
					class="textarea textarea-bordered textarea-xs flex-1 resize-none leading-snug"
					data-testid="copilot-input"
					placeholder="Ask about CVEs, Falco, Gatekeeper, or request a remediation plan..."
					bind:value={copilot.draftInput}
					onkeydown={handleKeydown}
				></textarea>
				{#if copilot.busy}
					<button
						type="button"
						class="btn btn-error btn-sm"
						data-testid="copilot-stop-btn"
						onclick={() => copilot.abortCurrent()}
					>
						Stop
					</button>
				{:else}
					<button
						type="submit"
						class="btn btn-primary btn-sm"
						data-testid="copilot-send-btn"
						disabled={!copilot.draftInput.trim()}
					>
						Send
					</button>
				{/if}
			</div>
			<div class="text-[10px] opacity-55 text-center">
				100% In-Browser · Zero Server Proxy · Keys stored in browser localStorage
			</div>
		</form>
	</aside>
{/if}
