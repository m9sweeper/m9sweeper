/**
 * Svelte 5 reactive state wrapper for the Right-Docked In-Browser AI Security Copilot.
 *
 * Delegates all agent-loop orchestration, HITL plan execution, history sanitization, and
 * `localStorage`/`sessionStorage` persistence to the pure-TS module `lib/ai/engine.ts`.
 */
import { auth } from './auth.svelte';
import { toast } from './toast.svelte';
import { PROVIDER_CATALOG, unloadWebLlmEngine } from '../ai/providers';
import {
	executeApprovedPlan,
	loadSavedConfig,
	loadSavedWidth,
	runAgentTurn,
	saveConfigToStorage,
	saveDrawerWidth
} from '../ai/engine';
import type {
	AiProviderId,
	CopilotRouteContext,
	CopilotTurn,
	ProviderConfig
} from '../ai/types';

export function createCopilotStore() {
	let open = $state(false);
	let settingsOpen = $state(false);
	let width = $state(loadSavedWidth());
	let config = $state<ProviderConfig>(loadSavedConfig());
	let turns = $state<CopilotTurn[]>([]);
	let busy = $state(false);
	let draftInput = $state('');
	let webllmProgress = $state<{ text: string; progress?: number } | null>(null);
	let routeContext = $state<CopilotRouteContext>({
		path: '/private/dashboard',
		clusterId: null,
		clusterSection: null,
		orgSection: null,
		label: 'Dashboard'
	});

	let activeAbort: AbortController | null = null;
	let abortPlanExecution = false;

	function setOpen(v: boolean) {
		open = v;
	}

	function toggleOpen() {
		open = !open;
	}

	function setSettingsOpen(v: boolean) {
		settingsOpen = v;
	}

	function setWidth(px: number) {
		width = saveDrawerWidth(px);
	}

	function setContext(ctx: CopilotRouteContext) {
		routeContext = ctx;
	}

	function updateConfig(patch: Partial<ProviderConfig>) {
		const next: ProviderConfig = { ...config, ...patch };
		if (patch.provider && patch.provider !== config.provider && !patch.model) {
			next.model = PROVIDER_CATALOG[patch.provider].defaultModel;
		}
		config = next;
		saveConfigToStorage(next);
	}

	function selectProvider(provider: AiProviderId) {
		updateConfig({ provider, model: PROVIDER_CATALOG[provider].defaultModel });
	}

	function clearConversation() {
		abortCurrent();
		turns = [];
	}

	function abortCurrent() {
		activeAbort?.abort();
		activeAbort = null;
		busy = false;
	}

	async function unloadWebLlm() {
		await unloadWebLlmEngine();
		webllmProgress = null;
		toast.push('info', 'Unloaded WebLLM model from GPU memory');
	}

	function openWithPrompt(prompt: string, autoSend = false) {
		open = true;
		if (autoSend) {
			void sendPrompt(prompt);
		} else {
			draftInput = prompt;
		}
	}

	async function sendPrompt(rawPrompt?: string) {
		const text = (rawPrompt ?? draftInput).trim();
		if (!text || busy) return;
		draftInput = '';
		busy = true;
		activeAbort = new AbortController();

		const now = new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
		turns = [
			...turns,
			{
				id: `u-${Date.now()}`,
				role: 'user',
				content: text,
				timestamp: now
			}
		];

		const assistantId = `a-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
		const priorSnapshot = turns.slice();
		turns = [
			...turns,
			{
				id: assistantId,
				role: 'assistant',
				content: '',
				timestamp: now,
				toolTrace: [],
				streaming: true
			}
		];

		const userRoles = auth.user?.authorities ?? ['READ_ONLY'];

		try {
			const res = await runAgentTurn({
				config,
				contextLabel: routeContext.label,
				clusterId: routeContext.clusterId,
				userRoles,
				priorTurns: priorSnapshot,
				callbacks: {
					signal: activeAbort.signal,
					onProgress: (pText, progress) => {
						webllmProgress = { text: pText, progress };
					},
					onContentPreview: (content) => {
						turns = turns.map((t) => (t.id === assistantId ? { ...t, content } : t));
					},
					onToolTrace: (trace) => {
						turns = turns.map((t) => (t.id === assistantId ? { ...t, toolTrace: trace } : t));
					}
				}
			});

			turns = turns.map((t) =>
				t.id === assistantId
					? {
							...t,
							content: res.content,
							toolTrace: res.toolTrace,
							plan: res.plan,
							streaming: false
						}
					: t
			);
		} catch (err) {
			const isAbort = err instanceof DOMException && err.name === 'AbortError';
			const msg = isAbort ? 'Generation cancelled.' : err instanceof Error ? err.message : String(err);
			turns = turns.map((t) =>
				t.id === assistantId
					? {
							...t,
							content: isAbort ? 'Cancelled.' : '',
							error: isAbort ? undefined : msg,
							streaming: false
						}
					: t
			);
		} finally {
			webllmProgress = null;
			activeAbort = null;
			busy = false;
		}
	}

	function togglePlanStep(turnId: string, stepId: string) {
		turns = turns.map((t) => {
			if (t.id !== turnId || !t.plan || t.plan.status !== 'awaiting_approval') return t;
			return {
				...t,
				plan: {
					...t.plan,
					steps: t.plan.steps.map((s) =>
						s.id === stepId && s.authorized ? { ...s, checked: !s.checked } : s
					)
				}
			};
		});
	}

	function rejectPlan(turnId: string) {
		turns = turns.map((t) => {
			if (t.id !== turnId || !t.plan) return t;
			return { ...t, plan: { ...t.plan, status: 'rejected' } };
		});
		draftInput = 'Revise plan: ';
		toast.push('info', 'Plan rejected — no changes were executed');
	}

	function abortPlan() {
		abortPlanExecution = true;
	}

	async function approveAndExecutePlan(turnId: string) {
		const target = turns.find((t) => t.id === turnId);
		if (!target?.plan || target.plan.status !== 'awaiting_approval') return;

		abortPlanExecution = false;
		const outcome = await executeApprovedPlan({
			plan: target.plan,
			shouldAbort: () => abortPlanExecution,
			onUpdate: (nextPlan) => {
				turns = turns.map((t) => (t.id === turnId ? { ...t, plan: nextPlan } : t));
			}
		});

		if (outcome.aborted) {
			toast.push('info', 'Remaining plan steps aborted');
			return;
		}

		if (typeof window !== 'undefined') {
			window.dispatchEvent(new CustomEvent('m9:refresh'));
		}
		if (outcome.failedCount === 0) {
			toast.push('success', `Plan executed: ${outcome.completedCount} step(s) completed`);
		} else {
			toast.push('error', `Plan finished: ${outcome.completedCount} succeeded, ${outcome.failedCount} failed`);
		}
	}

	return {
		get open() {
			return open;
		},
		get settingsOpen() {
			return settingsOpen;
		},
		get width() {
			return width;
		},
		get config() {
			return config;
		},
		get turns() {
			return turns;
		},
		get busy() {
			return busy;
		},
		get draftInput() {
			return draftInput;
		},
		set draftInput(v: string) {
			draftInput = v;
		},
		get webllmProgress() {
			return webllmProgress;
		},
		get routeContext() {
			return routeContext;
		},
		setOpen,
		toggleOpen,
		setSettingsOpen,
		setWidth,
		setContext,
		updateConfig,
		selectProvider,
		clearConversation,
		abortCurrent,
		unloadWebLlm,
		openWithPrompt,
		sendPrompt,
		togglePlanStep,
		rejectPlan,
		abortPlan,
		approveAndExecutePlan
	};
}

export const copilot = createCopilotStore();
