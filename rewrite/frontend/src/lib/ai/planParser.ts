import { ACTION_TOOLS, READ_TOOLS } from './tools';
import type { ActionPlan, ActionPlanStep, RiskLevel } from './types';

export interface ParsedToolCall {
	tool: string;
	args: Record<string, unknown>;
}

const TOOL_BLOCK_RE = /```m9-tool\s*([\s\S]*?)```/i;
const PLAN_BLOCK_RE = /```m9-plan\s*([\s\S]*?)```/i;

export function extractReadToolCall(text: string): ParsedToolCall | null {
	const m = TOOL_BLOCK_RE.exec(text);
	if (!m) return null;
	try {
		const parsed = JSON.parse(m[1].trim()) as { tool?: unknown; args?: unknown };
		if (typeof parsed.tool !== 'string' || !READ_TOOLS[parsed.tool]) return null;
		const args =
			typeof parsed.args === 'object' && parsed.args !== null && !Array.isArray(parsed.args)
				? (parsed.args as Record<string, unknown>)
				: {};
		return { tool: parsed.tool, args };
	} catch {
		return null;
	}
}

function highestRisk(steps: ActionPlanStep[]): RiskLevel {
	if (steps.some((s) => s.risk === 'high')) return 'high';
	if (steps.some((s) => s.risk === 'medium')) return 'medium';
	return 'low';
}

export function extractActionPlan(text: string, userRoles: string[]): ActionPlan | null {
	const m = PLAN_BLOCK_RE.exec(text);
	if (!m) return null;
	try {
		const parsed = JSON.parse(m[1].trim()) as {
			title?: unknown;
			summary?: unknown;
			steps?: Array<{ tool?: unknown; args?: unknown }>;
		};
		if (!Array.isArray(parsed.steps) || parsed.steps.length === 0) return null;

		const builtSteps: ActionPlanStep[] = [];
		for (const raw of parsed.steps) {
			if (typeof raw?.tool !== 'string') continue;
			const spec = ACTION_TOOLS[raw.tool];
			if (!spec) continue;
			const args =
				typeof raw.args === 'object' && raw.args !== null && !Array.isArray(raw.args)
					? (raw.args as Record<string, unknown>)
					: {};
			const step = spec.buildStep(args, userRoles, builtSteps.length + 1);
			if (step) builtSteps.push(step);
		}
		if (builtSteps.length === 0) return null;

		return {
			id: `plan-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
			title: typeof parsed.title === 'string' && parsed.title.trim() ? parsed.title.trim() : 'Proposed Remediation Plan',
			summary: typeof parsed.summary === 'string' ? parsed.summary.trim() : '',
			risk: highestRisk(builtSteps),
			status: 'awaiting_approval',
			steps: builtSteps
		};
	} catch {
		return null;
	}
}

export function stripControlBlocks(text: string): string {
	return text
		.replace(/```m9-tool[\s\S]*?```/gi, '')
		.replace(/```m9-plan[\s\S]*?```/gi, '')
		.trim();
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
 * Minimal XSS-safe markdown renderer (escapes all HTML first, zero external deps).
 */
export function renderSafeMarkdown(raw: string): string {
	const escaped = escapeHtml(raw);
	const lines = escaped.split(/\r?\n/);
	const out: string[] = [];
	let inList = false;

	for (const line of lines) {
		const trimmed = line.trim();
		if (trimmed.startsWith('- ') || trimmed.startsWith('* ')) {
			if (!inList) {
				out.push('<ul class="list-disc pl-4 space-y-1 my-1">');
				inList = true;
			}
			out.push(`<li>${formatInline(trimmed.slice(2))}</li>`);
			continue;
		}
		if (inList) {
			out.push('</ul>');
			inList = false;
		}
		if (trimmed.startsWith('### ')) {
			out.push(`<h4 class="font-bold text-xs uppercase tracking-wide mt-2 mb-1">${formatInline(trimmed.slice(4))}</h4>`);
		} else if (trimmed.startsWith('## ')) {
			out.push(`<h3 class="font-bold text-sm mt-2 mb-1">${formatInline(trimmed.slice(3))}</h3>`);
		} else if (trimmed === '') {
			out.push('<div class="h-1.5"></div>');
		} else {
			out.push(`<p class="leading-relaxed">${formatInline(line)}</p>`);
		}
	}
	if (inList) out.push('</ul>');
	return out.join('');
}

function formatInline(text: string): string {
	return text
		.replace(/`([^`]+)`/g, '<code class="px-1 py-0.5 rounded bg-base-200 font-mono text-[11px]">$1</code>')
		.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
}
