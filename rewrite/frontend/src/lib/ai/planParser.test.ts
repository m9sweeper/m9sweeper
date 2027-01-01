import { describe, expect, it, vi } from 'vitest';

vi.mock('../api/client', () => ({
	api: { get: vi.fn(), post: vi.fn(), put: vi.fn(), del: vi.fn() }
}));

import {
	extractActionPlan,
	extractReadToolCall,
	renderSafeMarkdown,
	stripControlBlocks
} from './planParser';

describe('AI Copilot planParser & HITL guardrails', () => {
	it('extracts valid Tier-1 read-only tool calls and rejects unknown or mutating tools', () => {
		const valid = 'Let me check health:\n```m9-tool\n{"tool":"get_health_probes","args":{"clusterId":1}}\n```';
		expect(extractReadToolCall(valid)).toEqual({
			tool: 'get_health_probes',
			args: { clusterId: 1 }
		});

		const mutatingAttempt = '```m9-tool\n{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":true}}\n```';
		expect(extractReadToolCall(mutatingAttempt)).toBeNull();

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

	it('extracts and validates Tier-2 Human-in-the-Loop Action Plans with RBAC pre-flight', () => {
		const planText = `Here is the remediation plan:
\`\`\`m9-plan
{
  "title": "Cluster #1 Remediation",
  "summary": "Rescan images and enable admission webhook.",
  "steps": [
    { "tool": "scan_all_cluster_images", "args": { "clusterId": 1 } },
    { "tool": "toggle_admission_webhook", "args": { "clusterId": 1, "enabled": true } },
    { "tool": "create_exception", "args": { "title": "Temp override", "exceptionType": "override" } },
    { "tool": "unknown_dangerous_tool", "args": {} }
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
	});

	it('strips control blocks and escapes HTML/XSS in markdown output', () => {
		const raw = 'Intro <script>alert(1)</script>\n```m9-tool\n{"tool":"list_policies","args":{}}\n```\n- **Item** `code`';
		const stripped = stripControlBlocks(raw);
		expect(stripped).not.toContain('m9-tool');
		const html = renderSafeMarkdown(stripped);
		expect(html).not.toContain('<script>');
		expect(html).toContain('&lt;script&gt;');
		expect(html).toContain('<strong>Item</strong>');
		expect(html).toContain('<code');
	});
});
