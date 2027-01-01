/**
 * AI Copilot Control-Block Parser, HITL Guardrail Enforcer, and XSS-Safe Markdown Renderer.
 *
 * Strictly separates Tier-1 read-only calls (`m9-tool`) from Tier-2 mutating plans (`m9-plan`),
 * tolerates real-world LLM JSON quirks (trailing commas, `//` comments, `<think>` blocks,
 * argument aliases, fallback `json` fences), and NEVER auto-executes mutating tools.
 */
import { ACTION_TOOLS, READ_TOOLS } from './tools';
import type { ActionPlan, ActionPlanStep, RiskLevel } from './types';

export interface ParsedToolCall {
	tool: string;
	args: Record<string, unknown>;
}

const THINK_CLOSED_RE = /<think>[\s\S]*?<\/think>/gi;
const THINK_OPEN_RE = /<think>[\s\S]*$/i;
const TOOL_BLOCK_GLOBAL_RE = /```m9-tool(?:[ \t]+json)?[ \t]*\r?\n([\s\S]*?)(?:\r?\n```|```|$)/gi;
const PLAN_BLOCK_GLOBAL_RE = /```m9-plan(?:[ \t]+json)?[ \t]*\r?\n([\s\S]*?)(?:\r?\n```|```|$)/gi;
const GENERIC_JSON_BLOCK_GLOBAL_RE = /```json[ \t]*\r?\n([\s\S]*?)(?:\r?\n```|```)/gi;

/**
 * Removes `<think>...</think>` reasoning blocks (including unclosed streaming `<think>` tags)
 * emitted by reasoning models such as Qwen3.5 and DeepSeek.
 */
export function stripThinkingBlocks(text: string): string {
	return text.replace(THINK_CLOSED_RE, '').replace(THINK_OPEN_RE, '').trim();
}

/**
 * Strips single-line `//` comments outside string literals and trailing commas so slightly
 * imperfect LLM JSON inside `m9-tool` / `m9-plan` blocks parses cleanly.
 */
export function parseLooseJson(raw: string): unknown {
	const trimmed = raw.trim();
	try {
		return JSON.parse(trimmed);
	} catch {
		// Fall through to gentle sanitization
	}
	let cleaned = '';
	let inStr = false;
	let escaped = false;
	for (let i = 0; i < trimmed.length; i++) {
		const ch = trimmed[i];
		if (inStr) {
			cleaned += ch;
			if (escaped) {
				escaped = false;
			} else if (ch === '\\') {
				escaped = true;
			} else if (ch === '"') {
				inStr = false;
			}
			continue;
		}
		if (ch === '"') {
			inStr = true;
			cleaned += ch;
			continue;
		}
		if (ch === '/' && trimmed[i + 1] === '/') {
			while (i < trimmed.length && trimmed[i] !== '\n') i++;
			if (i < trimmed.length) cleaned += '\n';
			continue;
		}
		cleaned += ch;
	}
	cleaned = cleaned.replace(/,\s*([}\]])/g, '$1');
	return JSON.parse(cleaned);
}

/**
 * Extracts one or more top-level JSON values from a block (supports single objects, JSON arrays,
 * AND NDJSON / concatenated multi-line JSON objects inside one `m9-tool` block).
 */
export function parseLooseJsonValues(raw: string): unknown[] {
	try {
		const single = parseLooseJson(raw);
		return Array.isArray(single) ? single : [single];
	} catch {
		// Fall through to balanced-brace multi-object extraction
	}

	const objects: unknown[] = [];
	let depth = 0;
	let inStr = false;
	let escaped = false;
	let start = -1;

	for (let i = 0; i < raw.length; i++) {
		const ch = raw[i];
		if (inStr) {
			if (escaped) {
				escaped = false;
			} else if (ch === '\\') {
				escaped = true;
			} else if (ch === '"') {
				inStr = false;
			}
			continue;
		}
		if (ch === '"') {
			inStr = true;
			continue;
		}
		if (ch === '{') {
			if (depth === 0) start = i;
			depth++;
		} else if (ch === '}') {
			depth--;
			if (depth === 0 && start >= 0) {
				const slice = raw.slice(start, i + 1);
				start = -1;
				try {
					objects.push(parseLooseJson(slice));
				} catch {
					// Ignore malformed slice
				}
			}
		}
	}
	return objects;
}

function normalizeToolObject(raw: unknown): { tool: string; args: Record<string, unknown> } | null {
	if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return null;
	const obj = raw as Record<string, unknown>;
	const toolName =
		typeof obj.tool === 'string'
			? obj.tool.trim()
			: typeof obj.action === 'string'
				? obj.action.trim()
				: typeof obj.name === 'string'
					? obj.name.trim()
					: '';
	if (!toolName) return null;

	const nestedArgs = obj.args ?? obj.arguments ?? obj.parameters;
	if (typeof nestedArgs === 'object' && nestedArgs !== null && !Array.isArray(nestedArgs)) {
		return { tool: toolName, args: nestedArgs as Record<string, unknown> };
	}

	// Support flat tool arguments e.g. {"tool":"get_health_probes","clusterId":1}
	const flat: Record<string, unknown> = {};
	for (const [k, v] of Object.entries(obj)) {
		if (!['tool', 'action', 'name', 'args', 'arguments', 'parameters'].includes(k)) {
			flat[k] = v;
		}
	}
	return { tool: toolName, args: flat };
}

/**
 * Extracts all valid Tier-1 read-only tool calls from an assistant message.
 * Strictly ignores unknown tools and Tier-2 mutating tools (never auto-executes mutations).
 */
export function extractReadToolCalls(text: string): ParsedToolCall[] {
	const visible = stripThinkingBlocks(text);
	const found: ParsedToolCall[] = [];
	const seen = new Set<string>();

	const tryAdd = (rawBlock: string) => {
		const candidates = parseLooseJsonValues(rawBlock);
		for (const item of candidates) {
			const norm = normalizeToolObject(item);
			if (!norm || !READ_TOOLS[norm.tool]) continue;
			const key = `${norm.tool}:${JSON.stringify(norm.args)}`;
			if (!seen.has(key)) {
				seen.add(key);
				found.push(norm);
			}
		}
	};

	for (const match of visible.matchAll(TOOL_BLOCK_GLOBAL_RE)) {
		if (match[1]) tryAdd(match[1]);
	}

	// Rescue smaller local models that emit ```json {"tool": "<read_tool>", ...} ```
	if (found.length === 0) {
		for (const match of visible.matchAll(GENERIC_JSON_BLOCK_GLOBAL_RE)) {
			if (match[1]) tryAdd(match[1]);
		}
	}

	return found;
}

/**
 * Extracts the first valid Tier-1 read-only tool call (or `null` if none / mutating / unknown).
 */
export function extractReadToolCall(text: string): ParsedToolCall | null {
	return extractReadToolCalls(text)[0] ?? null;
}

/**
 * Detects when an LLM mistakenly attempts to invoke a Tier-2 mutating action tool inside an
 * `m9-tool` block so the harness can block execution and guide the model to emit `m9-plan`.
 */
export function detectBlockedMutatingToolCall(text: string): string | null {
	const visible = stripThinkingBlocks(text);
	for (const match of visible.matchAll(TOOL_BLOCK_GLOBAL_RE)) {
		if (!match[1]) continue;
		const candidates = parseLooseJsonValues(match[1]);
		for (const item of candidates) {
			const norm = normalizeToolObject(item);
			if (norm && ACTION_TOOLS[norm.tool]) {
				return norm.tool;
			}
		}
	}
	return null;
}

function highestRisk(steps: ActionPlanStep[]): RiskLevel {
	if (steps.some((s) => s.risk === 'high')) return 'high';
	if (steps.some((s) => s.risk === 'medium')) return 'medium';
	return 'low';
}

function buildPlanFromObject(raw: unknown, userRoles: string[]): ActionPlan | null {
	if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return null;
	const parsed = raw as {
		title?: unknown;
		summary?: unknown;
		steps?: unknown;
	};
	if (!Array.isArray(parsed.steps) || parsed.steps.length === 0) return null;

	const builtSteps: ActionPlanStep[] = [];
	for (const rawStep of parsed.steps) {
		const norm = normalizeToolObject(rawStep);
		if (!norm) continue;
		const spec = ACTION_TOOLS[norm.tool];
		if (!spec) continue;
		const step = spec.buildStep(norm.args, userRoles, builtSteps.length + 1);
		if (step) builtSteps.push(step);
	}
	if (builtSteps.length === 0) return null;

	return {
		id: `plan-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
		title:
			typeof parsed.title === 'string' && parsed.title.trim()
				? parsed.title.trim()
				: 'Proposed Remediation Plan',
		summary: typeof parsed.summary === 'string' ? parsed.summary.trim() : '',
		risk: highestRisk(builtSteps),
		status: 'awaiting_approval',
		steps: builtSteps
	};
}

/**
 * Extracts and validates a Tier-2 Human-in-the-Loop Action Plan from `m9-plan` (or fallback
 * `json` block containing a `steps` array of valid `ACTION_TOOLS`).
 */
export function extractActionPlan(text: string, userRoles: string[]): ActionPlan | null {
	const visible = stripThinkingBlocks(text);
	for (const match of visible.matchAll(PLAN_BLOCK_GLOBAL_RE)) {
		if (!match[1]) continue;
		try {
			const plan = buildPlanFromObject(parseLooseJson(match[1]), userRoles);
			if (plan) return plan;
		} catch {
			// Try subsequent m9-plan blocks if an earlier block was malformed
		}
	}

	// Rescue smaller models that emit ```json { "title": ..., "steps": [...] } ```
	for (const match of visible.matchAll(GENERIC_JSON_BLOCK_GLOBAL_RE)) {
		if (!match[1]) continue;
		try {
			const plan = buildPlanFromObject(parseLooseJson(match[1]), userRoles);
			if (plan) return plan;
		} catch {
			// Ignore non-plan json blocks
		}
	}
	return null;
}

/**
 * Strips thinking blocks, `m9-tool` / `m9-plan` blocks, and rescued tool/plan `json` blocks
 * from visible assistant prose.
 */
export function stripControlBlocks(text: string): string {
	let cleaned = stripThinkingBlocks(text)
		.replace(TOOL_BLOCK_GLOBAL_RE, '')
		.replace(PLAN_BLOCK_GLOBAL_RE, '');

	cleaned = cleaned.replace(GENERIC_JSON_BLOCK_GLOBAL_RE, (full, body: string) => {
		try {
			const parsed = parseLooseJson(body);
			if (typeof parsed === 'object' && parsed !== null && !Array.isArray(parsed)) {
				const rec = parsed as Record<string, unknown>;
				const norm = normalizeToolObject(rec);
				if (norm && (READ_TOOLS[norm.tool] || ACTION_TOOLS[norm.tool])) {
					return '';
				}
				if (Array.isArray(rec.steps) && rec.steps.some((s) => {
					const sn = normalizeToolObject(s);
					return sn !== null && Boolean(ACTION_TOOLS[sn.tool]);
				})) {
					return '';
				}
			}
		} catch {
			// Keep ordinary JSON snippets
		}
		return full;
	});

	return cleaned.trim();
}

export function escapeHtml(raw: string): string {
	return raw
		.replace(/&/g, '&amp;')
		.replace(/</g, '&lt;')
		.replace(/>/g, '&gt;')
		.replace(/"/g, '&quot;')
		.replace(/'/g, '&#39;');
}

/**
 * Minimal XSS-safe markdown renderer (strips `<think>` blocks, escapes all HTML first, zero external deps).
 */
export function renderSafeMarkdown(raw: string): string {
	const escaped = escapeHtml(stripThinkingBlocks(raw));
	const lines = escaped.split(/\r?\n/);
	const out: string[] = [];
	let inList = false;
	let inCode = false;
	let codeBuf: string[] = [];

	const closeList = () => {
		if (inList) {
			out.push('</ul>');
			inList = false;
		}
	};

	for (const line of lines) {
		const trimmed = line.trim();
		if (trimmed.startsWith('```')) {
			closeList();
			if (inCode) {
				out.push(
					`<pre class="p-2 rounded bg-base-100 border border-base-300 font-mono text-[11px] overflow-x-auto my-1.5"><code>${codeBuf.join('\n')}</code></pre>`
				);
				codeBuf = [];
				inCode = false;
			} else {
				inCode = true;
			}
			continue;
		}
		if (inCode) {
			codeBuf.push(line);
			continue;
		}

		if (trimmed.startsWith('- ') || trimmed.startsWith('* ') || /^\d+\.\s+/.test(trimmed)) {
			if (!inList) {
				out.push('<ul class="list-disc pl-4 space-y-1 my-1">');
				inList = true;
			}
			const itemText = trimmed.replace(/^(?:[-*]|\d+\.)\s+/, '');
			out.push(`<li>${formatInline(itemText)}</li>`);
			continue;
		}
		closeList();
		if (trimmed.startsWith('### ')) {
			out.push(`<h4 class="font-bold text-xs uppercase tracking-wide mt-2 mb-1">${formatInline(trimmed.slice(4))}</h4>`);
		} else if (trimmed.startsWith('## ')) {
			out.push(`<h3 class="font-bold text-sm mt-2 mb-1">${formatInline(trimmed.slice(3))}</h3>`);
		} else if (trimmed.startsWith('# ')) {
			out.push(`<h3 class="font-extrabold text-sm mt-2 mb-1">${formatInline(trimmed.slice(2))}</h3>`);
		} else if (trimmed === '') {
			out.push('<div class="h-1.5"></div>');
		} else {
			out.push(`<p class="leading-relaxed">${formatInline(line)}</p>`);
		}
	}
	closeList();
	if (inCode && codeBuf.length > 0) {
		out.push(
			`<pre class="p-2 rounded bg-base-100 border border-base-300 font-mono text-[11px] overflow-x-auto my-1.5"><code>${codeBuf.join('\n')}</code></pre>`
		);
	}
	return out.join('');
}

function formatInline(text: string): string {
	return text
		.replace(/`([^`]+)`/g, '<code class="px-1 py-0.5 rounded bg-base-200 font-mono text-[11px]">$1</code>')
		.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
}
