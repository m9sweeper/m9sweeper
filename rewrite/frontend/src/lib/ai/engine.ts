/**
 * Pure TypeScript Agent Loop, HITL Plan Executor, History Sanitizer & Storage Helpers.
 *
 * Kept free of Svelte runes so the exact production orchestration logic is 100% unit-testable
 * under Vitest and cleanly separated from `copilot.svelte.ts` UI reactivity.
 */
import { api } from '../api/client';
import { createDefaultProviderConfig, streamChatCompletion } from './providers';
import {
	detectBlockedMutatingToolCall,
	extractActionPlan,
	extractReadToolCalls,
	stripControlBlocks
} from './planParser';
import { buildSystemPrompt, READ_TOOLS } from './tools';
import type {
	ActionPlan,
	ActionPlanStep,
	ChatMessage,
	CopilotTurn,
	ProviderConfig,
	ToolTraceEntry
} from './types';

export const CONFIG_STORAGE_KEY = 'm9_copilot_config_v1';
export const WIDTH_STORAGE_KEY = 'm9_copilot_width_v1';
export const MAX_READ_HOPS = 5;

export function clampDrawerWidth(px: number): number {
	return Math.max(360, Math.min(680, Math.round(px)));
}

export function loadSavedWidth(): number {
	if (typeof localStorage === 'undefined') return 440;
	const n = Number(localStorage.getItem(WIDTH_STORAGE_KEY));
	if (Number.isFinite(n) && n >= 360 && n <= 680) return n;
	return 440;
}

export function saveDrawerWidth(px: number): number {
	const clamped = clampDrawerWidth(px);
	if (typeof localStorage !== 'undefined') {
		try {
			localStorage.setItem(WIDTH_STORAGE_KEY, String(clamped));
		} catch {
			// storage quota or private mode
		}
	}
	return clamped;
}

/**
 * Loads provider configuration from storage, checking `sessionStorage` first so
 * `rememberKeys: false` keeps the session-only API key alive across page reloads
 * while never persisting secrets into `localStorage`.
 */
export function loadSavedConfig(): ProviderConfig {
	const fallback = createDefaultProviderConfig();
	if (typeof localStorage === 'undefined' && typeof sessionStorage === 'undefined') return fallback;
	try {
		const sessionRaw = typeof sessionStorage !== 'undefined' ? sessionStorage.getItem(CONFIG_STORAGE_KEY) : null;
		const localRaw = typeof localStorage !== 'undefined' ? localStorage.getItem(CONFIG_STORAGE_KEY) : null;
		const raw = sessionRaw ?? localRaw;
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

export function saveConfigToStorage(cfg: ProviderConfig): void {
	if (typeof localStorage === 'undefined' && typeof sessionStorage === 'undefined') return;
	try {
		if (cfg.rememberKeys) {
			localStorage?.setItem(CONFIG_STORAGE_KEY, JSON.stringify(cfg));
			sessionStorage?.removeItem(CONFIG_STORAGE_KEY);
		} else {
			sessionStorage?.setItem(CONFIG_STORAGE_KEY, JSON.stringify(cfg));
			localStorage?.setItem(CONFIG_STORAGE_KEY, JSON.stringify({ ...cfg, apiKey: '' }));
		}
	} catch {
		// storage quota or private mode
	}
}

/**
 * Builds an LLM-safe conversation history (dropping errored/empty assistant turns and merging
 * consecutive same-role messages so strict providers like Anthropic and Gemini never HTTP 400).
 */
export function buildSanitizedHistory(
	systemPrompt: string,
	priorTurns: ReadonlyArray<Pick<CopilotTurn, 'role' | 'content' | 'error'>>
): ChatMessage[] {
	const cleaned: ChatMessage[] = [];
	for (const t of priorTurns.slice(-10)) {
		const text = t.content.trim();
		if (!text || t.error) continue;
		const prev = cleaned[cleaned.length - 1];
		if (prev && prev.role === t.role) {
			prev.content = `${prev.content}\n\n${text}`;
		} else {
			cleaned.push({ role: t.role, content: text });
		}
	}
	return [{ role: 'system', content: systemPrompt }, ...cleaned];
}

export interface AgentTurnCallbacks {
	onProgress?: (text: string, progress?: number) => void;
	onContentPreview?: (content: string) => void;
	onToolTrace?: (trace: ToolTraceEntry[]) => void;
	signal?: AbortSignal;
}

export interface AgentTurnResult {
	content: string;
	toolTrace: ToolTraceEntry[];
	plan?: ActionPlan;
	blockedMutatingAttempts: string[];
}

/**
 * Runs a single multi-hop Copilot conversation turn:
 * 1. Auto-executes Tier-1 `m9-tool` read calls (parallelized per hop, bounded by `MAX_READ_HOPS`).
 * 2. Strictly refuses Tier-2 mutating tools inside `m9-tool` via `SECURITY_GUARD` self-correction.
 * 3. Extracts an `awaiting_approval` Tier-2 `ActionPlan` with RBAC pre-flight from the final reply.
 */
export async function runAgentTurn(opts: {
	config: ProviderConfig;
	contextLabel: string;
	clusterId: number | null;
	userRoles: string[];
	priorTurns: ReadonlyArray<Pick<CopilotTurn, 'role' | 'content' | 'error'>>;
	callbacks?: AgentTurnCallbacks;
}): Promise<AgentTurnResult> {
	const systemPrompt = buildSystemPrompt(opts.contextLabel, opts.clusterId, opts.userRoles);
	const history = buildSanitizedHistory(systemPrompt, opts.priorTurns);
	const toolTrace: ToolTraceEntry[] = [];
	const blockedMutatingAttempts: string[] = [];

	let finalOutput = '';
	for (let hop = 0; hop <= MAX_READ_HOPS; hop++) {
		let hopText = '';
		const rawResponse = await streamChatCompletion(opts.config, history, {
			signal: opts.callbacks?.signal,
			onProgress: opts.callbacks?.onProgress,
			onThinking: () => {
				if (!hopText) {
					opts.callbacks?.onContentPreview?.(
						toolTrace.length > 0 ? 'Analyzing tool output...' : 'Reasoning...'
					);
				}
			},
			onToken: (delta) => {
				hopText += delta;
				const preview = stripControlBlocks(hopText);
				opts.callbacks?.onContentPreview?.(
					preview || (toolTrace.length > 0 ? 'Analyzing tool output...' : 'Thinking...')
				);
			}
		});

		const toolCalls = hop < MAX_READ_HOPS ? extractReadToolCalls(rawResponse) : [];
		if (toolCalls.length > 0) {
			const results = await Promise.all(
				toolCalls.map(async (tc) => {
					const spec = READ_TOOLS[tc.tool];
					let toolResult: unknown;
					let ok = true;
					try {
						toolResult = await spec.execute(tc.args);
					} catch (err) {
						ok = false;
						toolResult = { error: err instanceof Error ? err.message : String(err) };
					}
					const serialized = JSON.stringify(toolResult);
					const bounded =
						serialized.length > 6000 ? `${serialized.slice(0, 6000)}...(truncated)` : serialized;
					return { tc, bounded, ok };
				})
			);
			for (const r of results) {
				toolTrace.push({
					tool: r.tc.tool,
					args: r.tc.args,
					summary: r.ok ? `${r.bounded.length} chars` : 'error',
					ok: r.ok
				});
			}
			opts.callbacks?.onToolTrace?.([...toolTrace]);
			history.push({ role: 'assistant', content: rawResponse });
			const resultText = results
				.map((r) => `TOOL_RESULT (${r.tc.tool}):\n${r.bounded}`)
				.join('\n\n');
			history.push({
				role: 'user',
				content: `${resultText}\n\nNow provide your concise grounded analysis (and propose an m9-plan block if any mutating remediation action was requested).`
			});
			continue;
		}

		const blockedAction = hop < MAX_READ_HOPS ? detectBlockedMutatingToolCall(rawResponse) : null;
		if (blockedAction && !extractActionPlan(rawResponse, opts.userRoles)) {
			blockedMutatingAttempts.push(blockedAction);
			history.push({ role: 'assistant', content: rawResponse });
			history.push({
				role: 'user',
				content: `SECURITY_GUARD: "${blockedAction}" is a mutating Tier-2 tool and CANNOT be invoked inside m9-tool. Emit an \`\`\`m9-plan block instead so the operator can review and approve it.`
			});
			continue;
		}

		finalOutput = rawResponse;
		break;
	}

	const plan = extractActionPlan(finalOutput, opts.userRoles) ?? undefined;
	const content =
		stripControlBlocks(finalOutput) ||
		(plan ? `I prepared a ${plan.steps.length}-step action plan below for your review and approval.` : finalOutput);

	return {
		content,
		toolTrace,
		plan,
		blockedMutatingAttempts
	};
}

export async function executeStepRequest(step: ActionPlanStep): Promise<unknown> {
	if (step.method === 'POST') return api.post(step.path, step.body);
	if (step.method === 'PUT') return api.put(step.path, step.body);
	return api.del(step.path);
}

/**
 * Executes checked & authorized steps of an approved HITL `ActionPlan` sequentially,
 * honoring mid-plan abort requests and capturing per-step success/failure/skip statuses.
 */
export async function executeApprovedPlan(opts: {
	plan: ActionPlan;
	shouldAbort: () => boolean;
	onUpdate: (nextPlan: ActionPlan) => void;
}): Promise<{ plan: ActionPlan; completedCount: number; failedCount: number; aborted: boolean }> {
	let current: ActionPlan = { ...opts.plan, status: 'executing', steps: opts.plan.steps.map((s) => ({ ...s })) };
	opts.onUpdate(current);

	let completedCount = 0;
	let failedCount = 0;

	const patchStep = (stepId: string, patch: Partial<ActionPlanStep>) => {
		current = {
			...current,
			steps: current.steps.map((s) => (s.id === stepId ? { ...s, ...patch } : s))
		};
		opts.onUpdate(current);
	};

	for (const step of current.steps) {
		if (opts.shouldAbort()) {
			current = {
				...current,
				status: 'aborted',
				steps: current.steps.map((s) =>
					s.status === 'pending' ? { ...s, status: 'skipped', resultMessage: 'Aborted by operator' } : s
				)
			};
			opts.onUpdate(current);
			return { plan: current, completedCount, failedCount, aborted: true };
		}

		if (!step.checked || !step.authorized) {
			patchStep(step.id, {
				status: 'skipped',
				resultMessage: step.authorized ? 'Unchecked' : 'Insufficient role'
			});
			continue;
		}

		patchStep(step.id, { status: 'running' });

		try {
			await executeStepRequest(step);
			completedCount++;
			patchStep(step.id, { status: 'done', resultMessage: 'Succeeded' });
		} catch (err) {
			failedCount++;
			const errMsg = err instanceof Error ? err.message : 'Execution failed';
			patchStep(step.id, { status: 'failed', resultMessage: errMsg });
		}
	}

	current = { ...current, status: 'completed' };
	opts.onUpdate(current);
	return { plan: current, completedCount, failedCount, aborted: false };
}
