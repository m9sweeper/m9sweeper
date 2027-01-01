import { beforeEach, describe, expect, it, vi } from 'vitest';

const { apiMock } = vi.hoisted(() => ({
	apiMock: {
		get: vi.fn(),
		post: vi.fn(),
		put: vi.fn(),
		del: vi.fn()
	}
}));

vi.mock('../api/client', () => ({ api: apiMock }));

import { ACTION_TOOLS, buildSystemPrompt, READ_TOOLS } from './tools';

describe('AI Copilot Tool Registry (all 14 READ_TOOLS & 11 ACTION_TOOLS)', () => {
	beforeEach(() => {
		vi.clearAllMocks();
	});

	it('registers all 14 Tier-1 read tools and 11 Tier-2 action tools with zero name overlap', () => {
		const readNames = Object.keys(READ_TOOLS);
		const actionNames = Object.keys(ACTION_TOOLS);
		expect(readNames).toHaveLength(14);
		expect(actionNames).toHaveLength(11);
		for (const name of readNames) {
			expect(actionNames).not.toContain(name);
		}
	});

	it('executes every Tier-1 read tool with accurate URLs, query encoding, aliases, and bounds', async () => {
		apiMock.get.mockImplementation(async (path: string) => {
			if (path === '/api/clusters/2/images') {
				return Array.from({ length: 30 }, (_, i) => ({
					id: i + 1,
					url: 'docker.io',
					name: `app-${i}`,
					tag: '1.0',
					criticalIssues: i,
					majorIssues: 1,
					mediumIssues: 0,
					lowIssues: 0,
					runningInCluster: true,
					scanQueued: false,
					lastScanned: '2027-01-01T00:00:00Z'
				}));
			}
			if (path === '/api/clusters/2/images/7') {
				return { url: 'ghcr.io', name: 'org/api', tag: 'v2', criticalIssues: 1, majorIssues: 2, scanResults: [{ id: 99 }] };
			}
			if (path === '/api/images/scan/issues/99') {
				return Array.from({ length: 40 }, (_, i) => ({ cveId: `CVE-2026-${i}` }));
			}
			if (path.startsWith('/api/falco')) {
				return Array.from({ length: 30 }, (_, i) => ({ id: i + 1 }));
			}
			if (path === '/api/clusters/1/gatekeeper/constraint-template-blueprints') {
				return [{ name: 'k8srequiredlabels' }, { name: 'k8sallowedrepos' }];
			}
			if (path === '/api/policies' || path === '/api/scanners' || path === '/api/exceptions') {
				return Array.from({ length: 35 }, (_, i) => ({ id: i + 1 }));
			}
			return { ok: true, path };
		});
		apiMock.post.mockResolvedValue([{ score: 5, valid: true }]);

		await READ_TOOLS.get_cluster_summary.execute({ clusterId: 2 });
		expect(apiMock.get).toHaveBeenCalledWith('/api/clusters/2');
		expect(apiMock.get).toHaveBeenCalledWith('/api/k8s-pods/summary?clusterId=2');

		await READ_TOOLS.get_health_probes.execute({ clusterId: 3 });
		expect(apiMock.get).toHaveBeenCalledWith('/api/clusters/3/health-probes');

		const imgs = (await READ_TOOLS.list_images.execute({ clusterId: 2 })) as unknown[];
		expect(imgs).toHaveLength(25);

		const cves = (await READ_TOOLS.get_image_cves.execute({ clusterId: 2, imageId: 7 })) as {
			image: string;
			issues: unknown[];
		};
		expect(cves.image).toBe('ghcr.io/org/api:v2');
		expect(cves.issues).toHaveLength(25);
		await expect(READ_TOOLS.get_image_cves.execute({ clusterId: 2 })).rejects.toThrow('imageId is required');

		await READ_TOOLS.get_worst_images.execute({ clusterId: 4 });
		expect(apiMock.get).toHaveBeenCalledWith('/api/reports/worst-images?clusterId=4&limit=15');
		await READ_TOOLS.get_worst_images.execute({});
		expect(apiMock.get).toHaveBeenCalledWith('/api/reports/worst-images?limit=15');

		await READ_TOOLS.get_vulnerability_drift.execute({ clusterId: 4 });
		expect(apiMock.get).toHaveBeenCalledWith('/api/reports/vulnerability-difference?clusterId=4');

		const falco = (await READ_TOOLS.list_falco_events.execute({ clusterId: 1, priority: 'Critical' })) as unknown[];
		expect(falco).toHaveLength(20);
		expect(apiMock.get).toHaveBeenCalledWith('/api/falco?clusterId=1&priority=Critical');

		const gk = (await READ_TOOLS.get_gatekeeper_status.execute({ clusterId: 1 })) as {
			availableBlueprints: string[];
		};
		expect(gk.availableBlueprints).toEqual(['k8srequiredlabels', 'k8sallowedrepos']);

		const pol = (await READ_TOOLS.list_policies.execute({})) as { policies: unknown[]; scanners: unknown[] };
		expect(pol.policies).toHaveLength(20);
		expect(pol.scanners).toHaveLength(30);

		const exc = (await READ_TOOLS.list_exceptions.execute({})) as unknown[];
		expect(exc).toHaveLength(25);

		await READ_TOOLS.score_kubesec_manifest.execute({ manifest: 'kind: Pod' });
		expect(apiMock.post).toHaveBeenCalledWith('/api/kubesec', {
			manifest: 'kind: Pod',
			fileName: 'copilot-manifest.yaml'
		});
		await expect(READ_TOOLS.score_kubesec_manifest.execute({})).rejects.toThrow('manifest YAML is required');

		await READ_TOOLS.get_audit_report_json.execute({ clusterId: 2 });
		expect(apiMock.get).toHaveBeenCalledWith('/api/reports/security-audit-report?clusterId=2&format=json');

		// SBOM search supports both canonical args and common LLM aliases (packageName, maxVersion, runningOnly string)
		await READ_TOOLS.search_sbom_package.execute({
			packageName: 'openssl',
			maxVersion: '3.0.15',
			clusterId: 2,
			runningOnly: 'true'
		});
		expect(apiMock.get).toHaveBeenCalledWith(
			'/api/sbom/search?package=openssl&ltVersion=3.0.15&clusterId=2&runningOnly=true'
		);
		await expect(READ_TOOLS.search_sbom_package.execute({})).rejects.toThrow('package name is required');

		await READ_TOOLS.get_posture_audit.execute({ clusterId: 5 });
		expect(apiMock.get).toHaveBeenCalledWith('/api/clusters/5/posture-audit');
	});

	it('builds validated Tier-2 steps across all 11 ACTION_TOOLS with RBAC, risk levels, and slug sanitization', () => {
		const admin = ['ADMIN'];
		const ro = ['READ_ONLY'];

		const s1 = ACTION_TOOLS.rescan_image.buildStep({ clusterId: 2, imageId: 11 }, admin, 1)!;
		expect(s1.method).toBe('POST');
		expect(s1.path).toBe('/api/clusters/2/images/11/rescan');
		expect(s1.risk).toBe('low');
		expect(ACTION_TOOLS.rescan_image.buildStep({ clusterId: 2 }, admin, 1)).toBeNull();

		const s2 = ACTION_TOOLS.queue_image_scan.buildStep({ clusterId: 1, url: 'ghcr.io', name: 'org/web', tag: '1.2' }, admin, 2)!;
		expect(s2.path).toBe('/api/clusters/1/images');
		expect(s2.body).toEqual({ url: 'ghcr.io', name: 'org/web', tag: '1.2' });
		expect(ACTION_TOOLS.queue_image_scan.buildStep({ clusterId: 1 }, admin, 2)).toBeNull();

		const s3 = ACTION_TOOLS.scan_all_cluster_images.buildStep({ clusterId: 3 }, ro, 3)!;
		expect(s3.path).toBe('/api/clusters/3/images/scan-all');
		expect(s3.authorized).toBe(false);
		expect(s3.checked).toBe(false);

		// Coerces string boolean & value alias cleanly
		const s4 = ACTION_TOOLS.toggle_admission_webhook.buildStep({ clusterId: 1, enabled: 'true' }, admin, 4)!;
		expect(s4.method).toBe('PUT');
		expect(s4.path).toBe('/api/clusters/1/activate-webhook');
		expect(s4.body).toEqual({ value: true });
		expect(s4.risk).toBe('high');
		expect(ACTION_TOOLS.toggle_admission_webhook.buildStep({ clusterId: 1 }, admin, 4)).toBeNull();

		const s5 = ACTION_TOOLS.toggle_image_scanning_enforcement.buildStep({ clusterId: 2, value: false }, admin, 5)!;
		expect(s5.path).toBe('/api/clusters/2/activate-image-scanning-enforcement');
		expect(s5.body).toEqual({ value: false });
		expect(s5.risk).toBe('high');

		// READ_ONLY is forced to status='review' even if LLM tries status='approved'
		const s6Ro = ACTION_TOOLS.create_exception.buildStep(
			{ title: 'CVE Override', exceptionType: 'override', status: 'approved', altSeverity: 'LOW' },
			ro,
			6
		)!;
		expect(s6Ro.authorized).toBe(true);
		expect((s6Ro.body as Record<string, unknown>).status).toBe('review');
		expect((s6Ro.body as Record<string, unknown>).exceptionType).toBe('override');

		// Invalid exceptionType falls back safely to 'policy'
		const s6BadType = ACTION_TOOLS.create_exception.buildStep(
			{ title: 'Fallback Type', exceptionType: 'evil_type' },
			admin,
			6
		)!;
		expect((s6BadType.body as Record<string, unknown>).exceptionType).toBe('policy');

		const s7 = ACTION_TOOLS.create_policy.buildStep({ name: 'Zero Critical', enforcement: true }, admin, 7)!;
		expect(s7.path).toBe('/api/policies');
		expect(s7.risk).toBe('medium');

		const s8Ignore = ACTION_TOOLS.create_falco_rule.buildStep({ action: 'ignore', falcoRule: 'Terminal shell' }, admin, 8)!;
		expect(s8Ignore.risk).toBe('high');
		const s8Silence = ACTION_TOOLS.create_falco_rule.buildStep({ action: 'silence', falcoRule: 'Terminal shell' }, admin, 8)!;
		expect(s8Silence.risk).toBe('medium');
		expect(ACTION_TOOLS.create_falco_rule.buildStep({ action: 'drop_all', falcoRule: 'X' }, admin, 8)).toBeNull();

		const s9 = ACTION_TOOLS.save_falco_settings.buildStep(
			{ clusterId: 2, sendNotificationAnomaly: 'true', whoToNotify: 'invalidRole' },
			admin,
			9
		)!;
		expect(s9.path).toBe('/api/falco/2/settings');
		expect((s9.body as Record<string, unknown>).whoToNotify).toBe('allAdmin');
		expect((s9.body as Record<string, unknown>).sendNotificationAnomaly).toBe(true);

		// Gatekeeper templateName & constraintName are sanitized against path traversal
		const s10 = ACTION_TOOLS.create_gatekeeper_constraint.buildStep(
			{
				clusterId: 1,
				templateName: '../k8srequiredlabels',
				name: 'm9-labels',
				enforcementAction: 'deny',
				parameters: { labels: ['app'] }
			},
			admin,
			10
		)!;
		expect(s10.path).toBe('/api/clusters/1/gatekeeper/constraint-templates/..k8srequiredlabels/constraints');
		expect(s10.risk).toBe('high');

		const s11 = ACTION_TOOLS.delete_gatekeeper_constraint.buildStep(
			{ clusterId: 1, templateName: 'k8srequiredlabels', constraintName: 'c/1' },
			admin,
			11
		)!;
		expect(s11.method).toBe('DELETE');
		expect(s11.path).toBe('/api/clusters/1/gatekeeper/constraint-templates/k8srequiredlabels/constraints/c1');
		expect(s11.risk).toBe('high');
	});

	it('builds a grounded system prompt listing every tool, default clusterId, and READ_ONLY guidance', () => {
		const roPrompt = buildSystemPrompt('prod · images', 4, ['READ_ONLY']);
		expect(roPrompt).toContain('default clusterId=4');
		expect(roPrompt).toContain('READ_ONLY: only create_exception in review status is permitted');
		for (const name of Object.keys(READ_TOOLS)) {
			expect(roPrompt).toContain(name);
		}
		for (const name of Object.keys(ACTION_TOOLS)) {
			expect(roPrompt).toContain(name);
		}
	});
});
