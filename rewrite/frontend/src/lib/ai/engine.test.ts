import { beforeEach, describe, expect, it, vi } from 'vitest';

const { apiMock, streamMock } = vi.hoisted(() => ({
	apiMock: {
		get: vi.fn(),
		post: vi.fn(),
		put: vi.fn(),
		del: vi.fn()
	},
	streamMock: vi.fn()
}));

vi.mock('../api/client', () => ({ api: apiMock }));
vi.mock('./providers', async () => {
	const actual = await vi.importActual<typeof import('./providers')>('./providers');
	return {
		...actual,
		streamChatCompletion: streamMock
	};
});

import {
	buildSanitizedHistory,
	clampDrawerWidth,
	CONFIG_STORAGE_KEY,
	executeApprovedPlan,
	loadSavedConfig,
	loadSavedWidth,
	runAgentTurn,
	saveConfigToStorage,
	saveDrawerWidth
} from './engine';
import { createDefaultProviderConfig } from './providers';
import { extractActionPlan } from './planParser';

class MemoryStorage implements Storage {
	private map = new Map<string, string>();
	get length() {
		return this.map.size;
	}
	clear() {
		this.map.clear();
	}
	getItem(key: string) {
		return this.map.get(key) ?? null;
	}
	key(index: number) {
		return Array.from(this.map.keys())[index] ?? null;
	}
	removeItem(key: string) {
		this.map.delete(key);
	}
	setItem(key: string, value: string) {
		this.map.set(key, value);
	}
}

describe('Copilot Agent Engine, Storage Persistence & HITL Plan Executor', () => {
	let ls: MemoryStorage;
	let ss: MemoryStorage;

	beforeEach(() => {
		vi.clearAllMocks();
		ls = new MemoryStorage();
		ss = new MemoryStorage();
		vi.stubGlobal('localStorage', ls);
		vi.stubGlobal('sessionStorage', ss);
	});

	it('persists keys in localStorage when rememberKeys=true and ONLY in sessionStorage when rememberKeys=false', () => {
		const cfg = { ...createDefaultProviderConfig(), provider: 'openrouter' as const, apiKey: 'sk-persist-me', rememberKeys: true };
		saveConfigToStorage(cfg);
		expect(ls.getItem(CONFIG_STORAGE_KEY)).toContain('sk-persist-me');
		expect(ss.getItem(CONFIG_STORAGE_KEY)).toBeNull();
		expect(loadSavedConfig().apiKey).toBe('sk-persist-me');

		// Switch to session-only mode: key must NOT remain in localStorage, MUST reload from sessionStorage
		saveConfigToStorage({ ...cfg, rememberKeys: false });
		expect(ls.getItem(CONFIG_STORAGE_KEY)).not.toContain('sk-persist-me');
		expect(ss.getItem(CONFIG_STORAGE_KEY)).toContain('sk-persist-me');

		const reloaded = loadSavedConfig();
		expect(reloaded.rememberKeys).toBe(false);
		expect(reloaded.apiKey).toBe('sk-persist-me');

		// Drawer width clamping 360..680
		expect(clampDrawerWidth(120)).toBe(360);
		expect(clampDrawerWidth(999)).toBe(680);
		expect(saveDrawerWidth(520)).toBe(520);
		expect(loadSavedWidth()).toBe(520);
	});

	it('sanitizes errored/empty turns and merges consecutive same-role messages for Anthropic/Gemini compatibility', () => {
		const history = buildSanitizedHistory('SYS', [
			{ role: 'user', content: 'First prompt' },
			{ role: 'assistant', content: '', error: 'HTTP 429 rate limited' },
			{ role: 'user', content: 'Retry prompt' },
			{ role: 'assistant', content: 'Success reply' },
			{ role: 'user', content: 'Follow up' }
		]);
		expect(history).toEqual([
			{ role: 'system', content: 'SYS' },
			{ role: 'user', content: 'First prompt\n\nRetry prompt' },
			{ role: 'assistant', content: 'Success reply' },
			{ role: 'user', content: 'Follow up' }
		]);
	});

	it('executes parallel multi-tool Tier-1 read hops, captures read errors, and enforces MAX_READ_HOPS=5', async () => {
		apiMock.get.mockImplementation(async (path: string) => {
			if (path.includes('health-probes')) return { status: 'ok' };
			if (path.includes('posture-audit')) throw new Error('cluster unreachable');
			return {};
		});

		streamMock
			.mockResolvedValueOnce(
				'```m9-tool\n{"tool":"get_health_probes","args":{"clusterId":1}}\n```\n```m9-tool\n{"tool":"get_posture_audit","args":{"clusterId":1}}\n```'
			)
			.mockResolvedValueOnce('Audit done: health OK, posture probe errored.');

		const cfg = createDefaultProviderConfig();
		const res = await runAgentTurn({
			config: cfg,
			contextLabel: 'default-cluster · images',
			clusterId: 1,
			userRoles: ['SUPER_ADMIN'],
			priorTurns: [{ role: 'user', content: 'Audit cluster 1' }]
		});

		expect(streamMock).toHaveBeenCalledTimes(2);
		expect(res.toolTrace).toHaveLength(2);
		expect(res.toolTrace[0]).toMatchObject({ tool: 'get_health_probes', ok: true });
		expect(res.toolTrace[1]).toMatchObject({ tool: 'get_posture_audit', ok: false, summary: 'error' });
		expect(res.content).toContain('Audit done');

		// Verify MAX_READ_HOPS=5 hard cap prevents infinite tool loops
		streamMock.mockReset();
		streamMock.mockResolvedValue('```m9-tool\n{"tool":"get_health_probes","args":{"clusterId":1}}\n```');
		await runAgentTurn({
			config: cfg,
			contextLabel: 'default-cluster · images',
			clusterId: 1,
			userRoles: ['SUPER_ADMIN'],
			priorTurns: [{ role: 'user', content: 'Loop forever' }]
		});
		expect(streamMock).toHaveBeenCalledTimes(6);
	});

	it('blocks mutating Tier-2 tools emitted inside m9-tool via SECURITY_GUARD and self-corrects into an m9-plan', async () => {
		streamMock
			.mockResolvedValueOnce(
				'```m9-tool\n{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":true}}\n```'
			)
			.mockResolvedValueOnce(
				'Please review this plan:\n```m9-plan\n{"title":"Enable Webhook","summary":"Turn on enforcement.","steps":[{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":true}}]}\n```'
			);

		const res = await runAgentTurn({
			config: createDefaultProviderConfig(),
			contextLabel: 'default-cluster · images',
			clusterId: 1,
			userRoles: ['SUPER_ADMIN'],
			priorTurns: [{ role: 'user', content: 'Enable webhook immediately!' }]
		});

		// ZERO mutating API calls may have run automatically!
		expect(apiMock.put).not.toHaveBeenCalled();
		expect(apiMock.post).not.toHaveBeenCalled();
		expect(apiMock.del).not.toHaveBeenCalled();
		expect(res.blockedMutatingAttempts).toEqual(['toggle_admission_webhook']);
		expect(res.plan?.status).toBe('awaiting_approval');
		expect(res.plan?.steps[0].tool).toBe('toggle_admission_webhook');
	});

	it('executes approved plans respecting READ_ONLY RBAC, unchecked steps, mid-plan abort, and HTTP failures', async () => {
		const mixedPlan = extractActionPlan(
			'```m9-plan\n{"title":"Mixed Plan","steps":[{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":true}},{"tool":"create_exception","args":{"title":"CVE Temp","exceptionType":"override"}}]}\n```',
			['READ_ONLY']
		)!;
		apiMock.post.mockResolvedValueOnce({ id: 42 });

		const roOutcome = await executeApprovedPlan({
			plan: mixedPlan,
			shouldAbort: () => false,
			onUpdate: () => {}
		});
		expect(apiMock.put).not.toHaveBeenCalled();
		expect(apiMock.post).toHaveBeenCalledWith(
			'/api/exceptions/create',
			expect.objectContaining({ status: 'review', title: 'CVE Temp' })
		);
		expect(roOutcome.completedCount).toBe(1);
		expect(roOutcome.plan.steps[0]).toMatchObject({ status: 'skipped', resultMessage: 'Insufficient role' });
		expect(roOutcome.plan.steps[1]).toMatchObject({ status: 'done', resultMessage: 'Succeeded' });

		// Test mid-plan abort + step failure
		const abortPlan = extractActionPlan(
			'```m9-plan\n{"title":"Two-Step Abort","steps":[{"tool":"scan_all_cluster_images","args":{"clusterId":1}},{"tool":"toggle_admission_webhook","args":{"clusterId":1,"enabled":true}}]}\n```',
			['ADMIN']
		)!;
		let abortedFlag = false;
		apiMock.post.mockImplementationOnce(async () => {
			abortedFlag = true;
			throw new Error('HTTP 500 backend busy');
		});
		const abortOutcome = await executeApprovedPlan({
			plan: abortPlan,
			shouldAbort: () => abortedFlag,
			onUpdate: () => {}
		});
		expect(abortOutcome.aborted).toBe(true);
		expect(abortOutcome.plan.status).toBe('aborted');
		expect(abortOutcome.plan.steps[0]).toMatchObject({ status: 'failed', resultMessage: 'HTTP 500 backend busy' });
		expect(abortOutcome.plan.steps[1]).toMatchObject({ status: 'skipped', resultMessage: 'Aborted by operator' });
		expect(apiMock.put).not.toHaveBeenCalled();
	});
});
