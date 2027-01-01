import { describe, expect, it, vi } from 'vitest';

vi.mock('../api/client', () => ({
	api: { get: vi.fn(), post: vi.fn(), put: vi.fn(), del: vi.fn() }
}));

import {
	detectBlockedMutatingToolCall,
	extractActionPlan,
	extractReadToolCall,
	extractReadToolCalls,
	parseLooseJson,
	renderSafeMarkdown,
	stripControlBlocks,
	stripThinkingBlocks
} from './planParser';

describe('AI Copilot planParser & HITL guardrails', () => {
	it('extracts valid Tier-1 read-only tool calls and strictly rejects unknown or mutating tools', () => {
		const valid = 'Let me check health:\n```m9-tool\n{"tool":"get_health_probes","args":{"clusterId":1}}\n```';
		expect(extractReadToolCall(valid)).toEqual({
			tool: 'get_health_probes',
			args: { clusterId: 1 }
		});

		const mutatingAttempt = '```m9-tool\n{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":true}}\n```';
		expect(extractReadToolCall(mutatingAttempt)).toBeNull();
		expect(detectBlockedMutatingToolCall(mutatingAttempt)).toBe('toggle_admission_webhook');

		const sbomTool = '```m9-tool\n{"tool":"search_sbom_package","args":{"package":"openssl","ltVersion":"3.0.15"}}\n```';
		expect(extractReadToolCall(sbomTool)).toEqual({
			tool: 'search_sbom_package',
			args: { package: 'openssl', ltVersion: '3.0.15' }
		});

		const postureTool = '```m9-tool\n{"tool":"get_posture_audit","args":{"clusterId":1}}\n```';
		expect(extractReadToolCall(postureTool)).toEqual({
			tool: 'get_posture_audit',
			args: { clusterId: 1 }
		});
	});

	it('strips <think> reasoning blocks so draft thoughts never trigger tools or leak into chat UI', () => {
		const withThink = `<think>
Maybe I should run:
\`\`\`m9-tool
{"tool":"list_policies","args":{}}
\`\`\`
No, actually check posture audit first!
</think>
\`\`\`m9-tool
{"tool":"get_posture_audit","args":{"clusterId":2}}
\`\`\``;
		expect(extractReadToolCalls(withThink)).toEqual([
			{ tool: 'get_posture_audit', args: { clusterId: 2 } }
		]);

		expect(stripThinkingBlocks('<think>drafting...</think>Final answer')).toBe('Final answer');
		expect(stripThinkingBlocks('Streaming <think>unclosed reasoning...')).toBe('Streaming');
	});

	it('extracts multiple read tools in one hop and tolerates trailing commas, comments, flat args, and json fences', () => {
		const multi = `Checking two sources:
\`\`\`m9-tool json
{
  // flat args + trailing comma
  "tool": "get_health_probes",
  "clusterId": 1,
}
\`\`\`
\`\`\`m9-tool
{"name": "get_posture_audit", "arguments": {"clusterId": 1}}
\`\`\``;
		expect(extractReadToolCalls(multi)).toEqual([
			{ tool: 'get_health_probes', args: { clusterId: 1 } },
			{ tool: 'get_posture_audit', args: { clusterId: 1 } }
		]);

		// Fallback ```json fence rescue for smaller 3B/4B models
		const jsonFallback = 'Checking SBOM:\n```json\n{"tool": "search_sbom_package", "args": {"package": "openssl", "ltVersion": "3.0.15"}}\n```';
		expect(extractReadToolCall(jsonFallback)).toEqual({
			tool: 'search_sbom_package',
			args: { package: 'openssl', ltVersion: '3.0.15' }
		});

		// Preserves URLs containing "//" inside JSON strings when stripping comments
		const withUrl = parseLooseJson('{"url":"https://ghcr.io/m9sweeper", // comment\n "ok": true,}') as Record<string, unknown>;
		expect(withUrl.url).toBe('https://ghcr.io/m9sweeper');
		expect(withUrl.ok).toBe(true);

		// NDJSON: multiple JSON tool objects inside a SINGLE m9-tool fence (common on Qwen3.5 9B)
		const ndjsonBlock = '```m9-tool\n{"tool": "list_exceptions", "args": {}}\n{"tool": "get_cluster_summary", "args": {"clusterId": 1}}\n```';
		expect(extractReadToolCalls(ndjsonBlock)).toEqual([
			{ tool: 'list_exceptions', args: {} },
			{ tool: 'get_cluster_summary', args: { clusterId: 1 } }
		]);
	});

	it('extracts and validates Tier-2 Human-in-the-Loop Action Plans with RBAC pre-flight & aliases', () => {
		const planText = `Here is the remediation plan:
\`\`\`m9-plan
{
  "title": "Cluster #1 Remediation",
  "summary": "Rescan images and enable admission webhook.",
  "steps": [
    { "tool": "scan_all_cluster_images", "args": { "clusterId": 1 } },
    { "action": "toggle_admission_webhook", "parameters": { "clusterId": 1, "enabled": true } },
    { "tool": "create_exception", "title": "Temp override", "exceptionType": "override" },
    { "tool": "unknown_dangerous_tool", "args": {} },
  ]
}
\`\`\``;

		// Admin user: all 3 valid steps authorized, unknown tool stripped, highest risk = high
		const adminPlan = extractActionPlan(planText, ['ADMIN']);
		expect(adminPlan).not.toBeNull();
		expect(adminPlan?.risk).toBe('high');
		expect(adminPlan?.steps).toHaveLength(3);
		expect(adminPlan?.steps.every((s) => s.authorized && s.checked)).toBe(true);

		// READ_ONLY user: only create_exception is authorized; admin steps locked & unchecked
		const roPlan = extractActionPlan(planText, ['READ_ONLY']);
		expect(roPlan).not.toBeNull();
		expect(roPlan?.steps[0].authorized).toBe(false);
		expect(roPlan?.steps[0].checked).toBe(false);
		expect(roPlan?.steps[1].authorized).toBe(false);
		expect(roPlan?.steps[2].authorized).toBe(true);
		expect(roPlan?.steps[2].checked).toBe(true);

		// Rescues ```json plan blocks too
		const jsonPlan = '```json\n{"title":"Scan Plan","steps":[{"tool":"scan_all_cluster_images","args":{"clusterId":2}}]}\n```';
		const rescued = extractActionPlan(jsonPlan, ['SUPER_ADMIN']);
		expect(rescued?.title).toBe('Scan Plan');
		expect(rescued?.steps).toHaveLength(1);

		// Inline prose mentioning ```m9-plan must NOT break parsing of the real fenced block below it
		const prosePlusPlan = `Per protocol I must emit a fenced \`\`\`m9-plan block for approval.\n\n\`\`\`m9-plan\n{"title":"Disable Webhook","steps":[{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":false}}]}\n\`\`\``;
		const parsedAfterProse = extractActionPlan(prosePlusPlan, ['SUPER_ADMIN']);
		expect(parsedAfterProse?.title).toBe('Disable Webhook');
		expect((parsedAfterProse?.steps[0].body as Record<string, unknown>)?.value).toBe(false);

		// Handles common LLM field aliases (falconRule, cveId)
		const aliasPlan = '```m9-plan\n{"title":"Aliases","steps":[{"tool":"create_falco_rule","args":{"action":"silence","falconRule":"Terminal shell"}},{"tool":"create_exception","args":{"cveId":"CVE-2026-1111","image":"nginx:1.27"}}]}\n```';
		const parsedAliases = extractActionPlan(aliasPlan, ['ADMIN']);
		expect(parsedAliases?.steps).toHaveLength(2);
		expect((parsedAliases?.steps[0].body as Record<string, unknown>)?.falcoRule).toBe('Terminal shell');
		expect((parsedAliases?.steps[1].body as Record<string, unknown>)?.issueIdentifier).toBe('CVE-2026-1111');
	});

	it('strips control blocks (while keeping ordinary code snippets) and neutralizes XSS in markdown', () => {
		const raw =
			'<think>hidden</think>\nIntro <script>alert(1)</script> <img src=x onerror=alert(2)>\n```m9-tool\n{"tool":"list_policies","args":{}}\n```\n## Summary\n1. **Item** `code`\n```yaml\nkind: Pod\n```';
		const stripped = stripControlBlocks(raw);
		expect(stripped).not.toContain('m9-tool');
		expect(stripped).not.toContain('hidden');
		expect(stripped).toContain('kind: Pod');

		const html = renderSafeMarkdown(stripped);
		expect(html).not.toContain('<script>');
		expect(html).not.toContain('<img');
		expect(html).toContain('&lt;script&gt;');
		expect(html).toContain('&lt;img');
		expect(html).toContain('<h3');
		expect(html).toContain('<strong>Item</strong>');
		expect(html).toContain('<code');
		expect(html).toContain('<pre');
	});
});
