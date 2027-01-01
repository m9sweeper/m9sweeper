/**
 * Svelte 5 reactive state machine for the Right-Docked In-Browser AI Security Copilot.
 *
 * Enforces the two-tier Human-in-the-Loop (HITL) safety architecture:
 * - Tier 1 (`m9-tool` blocks): read-only analysis tools auto-executed up to `MAX_READ_HOPS` (5) times.
 * - Tier 2 (`m9-plan` blocks): mutating actions strictly gated behind explicit user review,
 *   per-step checkboxes, client RBAC pre-flight, and server-side RBAC + `audit_logs` enforcement.
 * - Provider settings and API keys are stored strictly in browser `localStorage` (or `sessionStorage`).
 */
import { api } from '../api/client';
import { auth } from './auth.svelte';
import { toast } from './toast.svelte';
import {
	createDefaultProviderConfig,
	PROVIDER_CATALOG,
	streamChatCompletion,
	unloadWebLlmEngine
} from '../ai/providers';
import { extractActionPlan, extractReadToolCall, stripControlBlocks } from '../ai/planParser';
import { buildSystemPrompt, READ_TOOLS } from '../ai/tools';
import type {
	ActionPlanStep,
	AiProviderId,
	ChatMessage,
	CopilotRouteContext,
	CopilotTurn,
	ProviderConfig,
	ToolTraceEntry
} from '../ai/types';

const CONFIG_STORAGE_KEY = 'm9_copilot_config_v1';
const WIDTH_STORAGE_KEY = 'm9_copilot_width_v1';
const MAX_READ_HOPS = 5;

function loadSavedConfig(): ProviderConfig {
	const fallback = createDefaultProviderConfig();
	if (typeof window === 'undefined') return fallback;
	try {
		const raw = localStorage.getItem(CONFIG_STORAGE_KEY) ?? sessionStorage.getItem(CONFIG_STORAGE_KEY);
		if (!raw) return fallback;
		const parsed = JSON.parse(raw) as Partial<ProviderConfig>;
		return {
			...fallback,
			...parsed,
			rememberKeys: parsed.rememberKeys ?? true
		};
	} catch {
		return fallback;
	}
}

function saveConfigToStorage(cfg: ProviderConfig) {
	if (typeof window === 'undefined') return;
	try {
		if (cfg.rememberKeys) {
			localStorage.setItem(CONFIG_STORAGE_KEY, JSON.stringify(cfg));
			sessionStorage.removeItem(CONFIG_STORAGE_KEY);
		} else {
			sessionStorage.setItem(CONFIG_STORAGE_KEY, JSON.stringify(cfg));
			localStorage.setItem(CONFIG_STORAGE_KEY, JSON.stringify({ ...cfg, apiKey: '' }));
		}
	} catch {
		// storage quota or private mode
	}
}

function loadSavedWidth(): number {
	if (typeof window === 'undefined') return 440;
	const n = Number(localStorage.getItem(WIDTH_STORAGE_KEY));
	if (Number.isFinite(n) && n >= 360 && n <= 680) return n;
	return 440;
}

function createCopilotStore() {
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
		const clamped = Math.max(360, Math.min(680, Math.round(px)));
		width = clamped;
		if (typeof window !== 'undefined') {
			localStorage.setItem(WIDTH_STORAGE_KEY, String(clamped));
		}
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
		const toolTrace: ToolTraceEntry[] = [];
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
		const systemPrompt = buildSystemPrompt(routeContext.label, routeContext.clusterId, userRoles);

		const history: ChatMessage[] = [
			{ role: 'system', content: systemPrompt },
			...turns
				.slice(0, -1)
				.slice(-10)
				.map((t) => ({ role: t.role, content: t.content }))
		];

		try {
			let finalOutput = '';
			for (let hop = 0; hop <= MAX_READ_HOPS; hop++) {
				let hopText = '';
				const rawResponse = await streamChatCompletion(config, history, {
					signal: activeAbort.signal,
					onProgress: (pText, progress) => {
						webllmProgress = { text: pText, progress };
					},
					onToken: (delta) => {
						hopText += delta;
						const preview = stripControlBlocks(hopText);
						turns = turns.map((t) =>
							t.id === assistantId
								? { ...t, content: preview || (toolTrace.length > 0 ? 'Analyzing tool output...' : 'Thinking...') }
								: t
						);
					}
				});
				webllmProgress = null;

				const toolCall = hop < MAX_READ_HOPS ? extractReadToolCall(rawResponse) : null;
				if (toolCall) {
					const spec = READ_TOOLS[toolCall.tool];
					let toolResult: unknown;
					let ok = true;
					try {
						toolResult = await spec.execute(toolCall.args);
					} catch (err) {
						ok = false;
						toolResult = { error: err instanceof Error ? err.message : String(err) };
					}
					const serialized = JSON.stringify(toolResult);
					const bounded = serialized.length > 6000 ? `${serialized.slice(0, 6000)}...(truncated)` : serialized;
					toolTrace.push({
						tool: toolCall.tool,
						args: toolCall.args,
						summary: ok ? `${bounded.length} chars` : 'error',
						ok
					});
					turns = turns.map((t) =>
						t.id === assistantId ? { ...t, toolTrace: [...toolTrace] } : t
					);
					history.push({ role: 'assistant', content: rawResponse });
					history.push({
						role: 'user',
						content: `TOOL_RESULT (${toolCall.tool}):\n${bounded}\nNow continue your analysis or propose an m9-plan if action was requested.`
					});
					continue;
				}

				finalOutput = rawResponse;
				break;
			}

			const plan = extractActionPlan(finalOutput, userRoles) ?? undefined;
			const cleanContent =
				stripControlBlocks(finalOutput) ||
				(plan ? `I prepared a ${plan.steps.length}-step action plan below for your review and approval.` : finalOutput);

			turns = turns.map((t) =>
				t.id === assistantId
					? {
							...t,
							content: cleanContent,
							toolTrace: [...toolTrace],
							plan,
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

	async function executeStepRequest(step: ActionPlanStep): Promise<unknown> {
		if (step.method === 'POST') return api.post(step.path, step.body);
		if (step.method === 'PUT') return api.put(step.path, step.body);
		return api.del(step.path);
	}

	async function approveAndExecutePlan(turnId: string) {
		const target = turns.find((t) => t.id === turnId);
		if (!target?.plan || target.plan.status !== 'awaiting_approval') return;

		abortPlanExecution = false;
		turns = turns.map((t) =>
			t.id === turnId && t.plan ? { ...t, plan: { ...t.plan, status: 'executing' } } : t
		);

		let completedCount = 0;
		let failedCount = 0;

		for (const step of target.plan.steps) {
			if (abortPlanExecution) {
				turns = turns.map((t) =>
					t.id === turnId && t.plan
						? {
								...t,
								plan: {
									...t.plan,
									status: 'aborted',
									steps: t.plan.steps.map((s) =>
										s.status === 'pending' ? { ...s, status: 'skipped', resultMessage: 'Aborted by operator' } : s
									)
								}
							}
						: t
				);
				toast.push('info', 'Remaining plan steps aborted');
				return;
			}

			if (!step.checked || !step.authorized) {
				turns = turns.map((t) =>
					t.id === turnId && t.plan
						? {
								...t,
								plan: {
									...t.plan,
									steps: t.plan.steps.map((s) =>
										s.id === step.id
											? { ...s, status: 'skipped', resultMessage: step.authorized ? 'Unchecked' : 'Insufficient role' }
											: s
									)
								}
							}
						: t
				);
				continue;
			}

			turns = turns.map((t) =>
				t.id === turnId && t.plan
					? {
							...t,
							plan: {
								...t.plan,
								steps: t.plan.steps.map((s) => (s.id === step.id ? { ...s, status: 'running' } : s))
							}
						}
					: t
			);

			try {
				await executeStepRequest(step);
				completedCount++;
				turns = turns.map((t) =>
					t.id === turnId && t.plan
						? {
								...t,
								plan: {
									...t.plan,
									steps: t.plan.steps.map((s) =>
										s.id === step.id ? { ...s, status: 'done', resultMessage: 'Succeeded' } : s
									)
								}
							}
						: t
				);
			} catch (err) {
				failedCount++;
				const errMsg = err instanceof Error ? err.message : 'Execution failed';
				turns = turns.map((t) =>
					t.id === turnId && t.plan
						? {
								...t,
								plan: {
									...t.plan,
									steps: t.plan.steps.map((s) =>
										s.id === step.id ? { ...s, status: 'failed', resultMessage: errMsg } : s
									)
								}
							}
						: t
				);
			}
		}

		turns = turns.map((t) =>
			t.id === turnId && t.plan ? { ...t, plan: { ...t.plan, status: 'completed' } } : t
		);

		if (typeof window !== 'undefined') {
			window.dispatchEvent(new CustomEvent('m9:refresh'));
		}
		if (failedCount === 0) {
			toast.push('success', `Plan executed: ${completedCount} step(s) completed`);
		} else {
			toast.push('error', `Plan finished: ${completedCount} succeeded, ${failedCount} failed`);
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
