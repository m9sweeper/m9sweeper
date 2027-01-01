/**
 * AI Security Copilot Tool Registry & System Prompt Builder.
 *
 * Strictly separates Tier-1 read-only inspection tools (`READ_TOOLS`, auto-executed)
 * from Tier-2 mutating action builders (`ACTION_TOOLS`, strictly plan-gated and never
 * invoked without explicit human approval).
 */
import { api } from '../api/client';
import type { ActionPlanStep, RiskLevel } from './types';

export interface ReadToolSpec {
	name: string;
	description: string;
	execute: (args: Record<string, unknown>) => Promise<unknown>;
}

export interface ActionToolSpec {
	name: string;
	description: string;
	requiredRoles: string[];
	buildStep: (
		args: Record<string, unknown>,
		userRoles: string[],
		index: number
	) => ActionPlanStep | null;
}

function asPositiveInt(v: unknown, fallback?: number): number | null {
	const n = Number(v);
	if (Number.isInteger(n) && n > 0) return n;
	return fallback ?? null;
}

function asStr(v: unknown, fallback = ''): string {
	return typeof v === 'string' ? v.trim() : fallback;
}

function asBool(v: unknown): boolean | null {
	if (typeof v === 'boolean') return v;
	if (typeof v === 'string') {
		const lower = v.trim().toLowerCase();
		if (lower === 'true') return true;
		if (lower === 'false') return false;
	}
	return null;
}

function hasAnyRole(userRoles: string[], allowed: string[]): boolean {
	return userRoles.some((r) => allowed.includes(r));
}

function safeSlug(v: string): string {
	return v.replace(/[^a-zA-Z0-9._-]/g, '');
}

/**
 * Tier 1: Read-Only Analysis Tools (auto-executed during analysis; zero state mutation).
 */
export const READ_TOOLS: Record<string, ReadToolSpec> = {
	get_cluster_summary: {
		name: 'get_cluster_summary',
		description: 'Get cluster details and pod compliance summary. Args: { clusterId: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			const [cluster, pods] = await Promise.all([
				api.get<Record<string, unknown>>(`/api/clusters/${cid}`),
				api.get<Record<string, unknown>>(`/api/k8s-pods/summary?clusterId=${cid}`)
			]);
			return { cluster, podCompliance: pods };
		}
	},
	get_health_probes: {
		name: 'get_health_probes',
		description: 'Get live 6-component health probes (K8s API, Webhook TLS, Trawler, Gatekeeper, Falco, Benchmarks). Args: { clusterId: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			return api.get(`/api/clusters/${cid}/health-probes`);
		}
	},
	list_images: {
		name: 'list_images',
		description: 'List tracked container images in a cluster (top 25). Args: { clusterId: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			const rows = await api.get<Array<Record<string, unknown>>>(`/api/clusters/${cid}/images`);
			return rows.slice(0, 25).map((r) => ({
				id: r.id,
				ref: `${r.url}/${r.name}:${r.tag}`,
				critical: r.criticalIssues,
				major: r.majorIssues,
				medium: r.mediumIssues,
				low: r.lowIssues,
				running: r.runningInCluster,
				scanQueued: r.scanQueued,
				lastScanned: r.lastScanned
			}));
		}
	},
	get_image_cves: {
		name: 'get_image_cves',
		description: 'Inspect scan history and top 25 CVEs for an image. Args: { clusterId: number, imageId: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			const iid = asPositiveInt(args.imageId);
			if (!iid) throw new Error('imageId is required');
			const detail = await api.get<Record<string, any>>(`/api/clusters/${cid}/images/${iid}`);
			const results = (detail.scanResults as Array<Record<string, unknown>>) ?? [];
			let issues: Array<Record<string, unknown>> = [];
			if (results.length > 0 && results[0].id) {
				const raw = await api.get<Array<Record<string, unknown>>>(
					`/api/images/scan/issues/${Number(results[0].id)}`
				);
				issues = raw.slice(0, 25);
			}
			return {
				image: `${detail.url}/${detail.name}:${detail.tag}`,
				critical: detail.criticalIssues,
				major: detail.majorIssues,
				issues
			};
		}
	},
	get_worst_images: {
		name: 'get_worst_images',
		description: 'List top vulnerable images ranked by Critical/High CVEs. Args: { clusterId?: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId);
			const q = cid ? `?clusterId=${cid}&limit=15` : '?limit=15';
			return api.get(`/api/reports/worst-images${q}`);
		}
	},
	get_vulnerability_drift: {
		name: 'get_vulnerability_drift',
		description: 'Get added/fixed/persisted CVE diff and multi-cluster posture drift. Args: { clusterId?: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId);
			const q = cid ? `?clusterId=${cid}` : '';
			return api.get(`/api/reports/vulnerability-difference${q}`);
		}
	},
	list_falco_events: {
		name: 'list_falco_events',
		description: 'List recent Falco runtime security events (latest 20). Args: { clusterId: number, priority?: string }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			const prio = asStr(args.priority);
			const q = prio ? `&priority=${encodeURIComponent(prio)}` : '';
			const rows = await api.get<Array<Record<string, unknown>>>(`/api/falco?clusterId=${cid}${q}`);
			return rows.slice(0, 20);
		}
	},
	get_gatekeeper_status: {
		name: 'get_gatekeeper_status',
		description: 'Check OPA Gatekeeper installation status, active templates, and embedded Rego v1 blueprints. Args: { clusterId: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			const [status, blueprints] = await Promise.all([
				api.get<Record<string, unknown>>(`/api/clusters/${cid}/gatekeeper`),
				api.get<Array<{ name: string }>>(`/api/clusters/${cid}/gatekeeper/constraint-template-blueprints`)
			]);
			return { ...status, availableBlueprints: blueprints.map((b) => b.name) };
		}
	},
	list_policies: {
		name: 'list_policies',
		description: 'List organization vulnerability policies and scanners. Args: {}',
		execute: async () => {
			const [policies, scanners] = await Promise.all([
				api.get<Array<Record<string, unknown>>>('/api/policies'),
				api.get<Array<Record<string, unknown>>>('/api/scanners')
			]);
			return { policies: policies.slice(0, 20), scanners: scanners.slice(0, 30) };
		}
	},
	list_exceptions: {
		name: 'list_exceptions',
		description: 'List policy, override, and gatekeeper exceptions. Args: {}',
		execute: async () => {
			const rows = await api.get<Array<Record<string, unknown>>>('/api/exceptions');
			return rows.slice(0, 25);
		}
	},
	score_kubesec_manifest: {
		name: 'score_kubesec_manifest',
		description: 'Score a Kubernetes YAML manifest natively with Rust Kubesec (read-only). Args: { manifest: string }',
		execute: async (args) => {
			const manifest = asStr(args.manifest);
			if (!manifest) throw new Error('manifest YAML is required');
			return api.post('/api/kubesec', { manifest, fileName: 'copilot-manifest.yaml' });
		}
	},
	get_audit_report_json: {
		name: 'get_audit_report_json',
		description: 'Get the 5-section executive Security Audit Report summary JSON. Args: { clusterId: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			return api.get(`/api/reports/security-audit-report?clusterId=${cid}&format=json`);
		}
	},
	search_sbom_package: {
		name: 'search_sbom_package',
		description:
			'Search CycloneDX SBOMs across clusters ("Where is package X running?"), optionally filtering versions < ltVersion (e.g. openssl < 3.0.15). Args: { package: string, ltVersion?: string, clusterId?: number, runningOnly?: boolean }',
		execute: async (args) => {
			const pkg = asStr(args.package) || asStr(args.packageName) || asStr(args.name);
			if (!pkg) throw new Error('package name is required');
			const params = new URLSearchParams({ package: pkg });
			const lt = asStr(args.ltVersion) || asStr(args.maxVersion) || asStr(args.versionLt);
			if (lt) params.set('ltVersion', lt);
			const cid = asPositiveInt(args.clusterId);
			if (cid) params.set('clusterId', String(cid));
			if (asBool(args.runningOnly) === true) params.set('runningOnly', 'true');
			return api.get(`/api/sbom/search?${params.toString()}`);
		}
	},
	get_posture_audit: {
		name: 'get_posture_audit',
		description:
			'Get Kubernetes RBAC (cluster-admin / wildcard * permissions) and Pod Security Admission (PSA restricted) posture audit findings for a cluster. Args: { clusterId: number }',
		execute: async (args) => {
			const cid = asPositiveInt(args.clusterId, 1)!;
			return api.get(`/api/clusters/${cid}/posture-audit`);
		}
	}
};

/**
 * Tier 2: Mutating Action Tools (STRICTLY PLAN-GATED — NEVER auto-executed without human approval).
 */
export const ACTION_TOOLS: Record<string, ActionToolSpec> = {
	rescan_image: {
		name: 'rescan_image',
		description: 'Queue a Trivy rescan for an image. Args: { clusterId: number, imageId: number, label?: string }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			const iid = asPositiveInt(args.imageId);
			if (!cid || !iid) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			return {
				id: `step-${idx}`,
				tool: 'rescan_image',
				title: asStr(args.label) || `Rescan image #${iid} in cluster #${cid}`,
				method: 'POST',
				path: `/api/clusters/${cid}/images/${iid}/rescan`,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'low',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	queue_image_scan: {
		name: 'queue_image_scan',
		description: 'Add and queue a new container image for Trivy scanning. Args: { clusterId: number, url: string, name: string, tag: string }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			const url = asStr(args.url) || asStr(args.registry) || 'docker.io';
			const name = asStr(args.name) || asStr(args.repository) || asStr(args.image);
			const tag = asStr(args.tag, 'latest');
			if (!cid || !name) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			return {
				id: `step-${idx}`,
				tool: 'queue_image_scan',
				title: `Queue Trivy scan for ${url}/${name}:${tag}`,
				method: 'POST',
				path: `/api/clusters/${cid}/images`,
				body: { url, name, tag },
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'low',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	scan_all_cluster_images: {
		name: 'scan_all_cluster_images',
		description: 'Queue a bulk Trivy scan for all active images in a cluster. Args: { clusterId: number }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			if (!cid) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			return {
				id: `step-${idx}`,
				tool: 'scan_all_cluster_images',
				title: `Trigger bulk Trivy Scan All for cluster #${cid}`,
				method: 'POST',
				path: `/api/clusters/${cid}/images/scan-all`,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'low',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	toggle_admission_webhook: {
		name: 'toggle_admission_webhook',
		description: 'Enable or disable Validating Admission Webhook enforcement on a cluster. Args: { clusterId: number, enabled: boolean }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			const enabled = asBool(args.enabled) ?? asBool(args.value);
			if (!cid || enabled === null) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			return {
				id: `step-${idx}`,
				tool: 'toggle_admission_webhook',
				title: `${enabled ? 'Enable' : 'Disable'} Admission Webhook enforcement on cluster #${cid}`,
				method: 'PUT',
				path: `/api/clusters/${cid}/activate-webhook`,
				body: { value: enabled },
				args: { ...args, clusterId: cid, enabled },
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'high',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	toggle_image_scanning_enforcement: {
		name: 'toggle_image_scanning_enforcement',
		description: 'Enable or disable Image Scanning Enforcement on a cluster. Args: { clusterId: number, enabled: boolean }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			const enabled = asBool(args.enabled) ?? asBool(args.value);
			if (!cid || enabled === null) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			return {
				id: `step-${idx}`,
				tool: 'toggle_image_scanning_enforcement',
				title: `${enabled ? 'Enable' : 'Disable'} Image Scanning Enforcement on cluster #${cid}`,
				method: 'PUT',
				path: `/api/clusters/${cid}/activate-image-scanning-enforcement`,
				body: { value: enabled },
				args: { ...args, clusterId: cid, enabled },
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'high',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	create_exception: {
		name: 'create_exception',
		description: 'Create a policy, override, or gatekeeper exception (READ_ONLY creates review request). Args: { title, reason, exceptionType, issueIdentifier?, imageMatch?, altSeverity?, endDate? }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'],
		buildStep: (args, userRoles, idx) => {
			const issueIdentifier = asStr(args.issueIdentifier) || asStr(args.cveId) || asStr(args.cve);
			const title = asStr(args.title) || asStr(args.name) || (issueIdentifier ? `Exception for ${issueIdentifier}` : '');
			if (!title) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY']);
			const rawType = (asStr(args.exceptionType) || asStr(args.type) || 'policy').toLowerCase();
			const exceptionType = ['policy', 'override', 'gatekeeper'].includes(rawType) ? rawType : 'policy';
			const rawStatus = asStr(args.status, 'review').toLowerCase();
			const adminStatus = ['review', 'approved', 'denied'].includes(rawStatus) ? rawStatus : 'review';
			const body = {
				title,
				reason: asStr(args.reason, 'Proposed via AI Copilot'),
				exceptionType,
				status: hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']) ? adminStatus : 'review',
				issueIdentifier,
				imageMatch: asStr(args.imageMatch) || asStr(args.image) || '%',
				altSeverity: asStr(args.altSeverity) || undefined,
				startDate: asStr(args.startDate) || new Date().toISOString().slice(0, 10),
				endDate: asStr(args.endDate) || undefined
			};
			return {
				id: `step-${idx}`,
				tool: 'create_exception',
				title: `Create ${body.exceptionType} exception "${title}"`,
				method: 'POST',
				path: '/api/exceptions/create',
				body,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN', 'READ_ONLY'],
				risk: 'medium',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	create_policy: {
		name: 'create_policy',
		description: 'Create an organization image scanning policy. Args: { name, description?, enabled?, enforcement? }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const name = asStr(args.name) || asStr(args.title);
			if (!name) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			const body = {
				name,
				description: asStr(args.description),
				enabled: typeof args.enabled === 'boolean' ? args.enabled : true,
				enforcement: typeof args.enforcement === 'boolean' ? args.enforcement : true
			};
			return {
				id: `step-${idx}`,
				tool: 'create_policy',
				title: `Create policy "${name}"`,
				method: 'POST',
				path: '/api/policies',
				body,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'medium',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	create_falco_rule: {
		name: 'create_falco_rule',
		description: 'Create a Falco ignore, silence, or email rule. Args: { action: "silence"|"ignore"|"email", falcoRule: string, image?: string }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const action = asStr(args.action, 'silence').toLowerCase();
			const falcoRule =
				asStr(args.falcoRule) || asStr(args.falconRule) || asStr(args.rule) || asStr(args.ruleName);
			if (!falcoRule || !['silence', 'ignore', 'email'].includes(action)) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			const body = {
				action,
				falcoRule,
				image: asStr(args.image),
				allClusters: typeof args.allClusters === 'boolean' ? args.allClusters : true,
				allNamespaces: typeof args.allNamespaces === 'boolean' ? args.allNamespaces : true
			};
			return {
				id: `step-${idx}`,
				tool: 'create_falco_rule',
				title: `Create Falco "${action}" rule for "${falcoRule}"`,
				method: 'POST',
				path: '/api/falco/rules',
				body,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: action === 'ignore' ? 'high' : 'medium',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	save_falco_settings: {
		name: 'save_falco_settings',
		description: 'Update cluster Falco email notification settings. Args: { clusterId, sendNotificationAnomaly, anomalyFrequencyDays?, whoToNotify?, emailList?, severityLevel? }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			if (!cid) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			const rawNotify = asStr(args.whoToNotify, 'allAdmin');
			const whoToNotify = ['allAdmin', 'allClusterAdmin', 'allUser', 'custom'].includes(rawNotify)
				? rawNotify
				: 'allAdmin';
			const body = {
				sendNotificationAnomaly: asBool(args.sendNotificationAnomaly) ?? Boolean(args.sendNotificationAnomaly),
				anomalyFrequencyDays: asPositiveInt(args.anomalyFrequencyDays, 1) ?? 1,
				whoToNotify,
				emailList: asStr(args.emailList),
				severityLevel: Array.isArray(args.severityLevel)
					? args.severityLevel
					: ['Emergency', 'Alert', 'Critical']
			};
			return {
				id: `step-${idx}`,
				tool: 'save_falco_settings',
				title: `Update Falco email notifications for cluster #${cid}`,
				method: 'POST',
				path: `/api/falco/${cid}/settings`,
				body,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'low',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	create_gatekeeper_constraint: {
		name: 'create_gatekeeper_constraint',
		description: 'Deploy an OPA Gatekeeper constraint for an installed template. Args: { clusterId, templateName, name?, kind?, enforcementAction?: "dryrun"|"warn"|"deny", parameters?: object }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			const tpl = safeSlug(asStr(args.templateName) || asStr(args.template));
			if (!cid || !tpl) return null;
			const rawEnf = (asStr(args.enforcementAction) || asStr(args.enforcement) || 'dryrun').toLowerCase();
			const enforcement = ['dryrun', 'warn', 'deny'].includes(rawEnf) ? rawEnf : 'dryrun';
			const risk: RiskLevel = enforcement === 'deny' ? 'high' : 'medium';
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			const cleanName = safeSlug(asStr(args.name));
			const body = {
				name: cleanName || undefined,
				kind: asStr(args.kind) || undefined,
				enforcementAction: enforcement,
				parameters: typeof args.parameters === 'object' && args.parameters !== null ? args.parameters : {}
			};
			return {
				id: `step-${idx}`,
				tool: 'create_gatekeeper_constraint',
				title: `Deploy Gatekeeper ${tpl} constraint (${enforcement}) on cluster #${cid}`,
				method: 'POST',
				path: `/api/clusters/${cid}/gatekeeper/constraint-templates/${tpl}/constraints`,
				body,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk,
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	},
	delete_gatekeeper_constraint: {
		name: 'delete_gatekeeper_constraint',
		description: 'Delete an OPA Gatekeeper constraint. Args: { clusterId, templateName, constraintName }',
		requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
		buildStep: (args, userRoles, idx) => {
			const cid = asPositiveInt(args.clusterId, 1);
			const tpl = safeSlug(asStr(args.templateName) || asStr(args.template));
			const cname = safeSlug(asStr(args.constraintName) || asStr(args.name));
			if (!cid || !tpl || !cname) return null;
			const authorized = hasAnyRole(userRoles, ['SUPER_ADMIN', 'ADMIN']);
			return {
				id: `step-${idx}`,
				tool: 'delete_gatekeeper_constraint',
				title: `Delete Gatekeeper constraint ${tpl}/${cname} on cluster #${cid}`,
				method: 'DELETE',
				path: `/api/clusters/${cid}/gatekeeper/constraint-templates/${tpl}/constraints/${cname}`,
				args,
				requiredRoles: ['SUPER_ADMIN', 'ADMIN'],
				risk: 'high',
				checked: authorized,
				authorized,
				status: 'pending'
			};
		}
	}
};

export function buildSystemPrompt(contextLabel: string, clusterId: number | null, userRoles: string[]): string {
	const readList = Object.values(READ_TOOLS)
		.map((t) => `- ${t.name}: ${t.description}`)
		.join('\n');
	const actionList = Object.values(ACTION_TOOLS)
		.map((t) => `- ${t.name}: ${t.description}`)
		.join('\n');
	const activeCluster = clusterId ?? 1;
	const isReadOnly =
		userRoles.length === 0 ||
		(!userRoles.includes('SUPER_ADMIN') && !userRoles.includes('ADMIN'));

	return `You are the m9sweeper v2 AI Security Copilot running 100% inside the operator's browser.
Current workspace context: ${contextLabel} (default clusterId=${activeCluster}).
Logged-in user roles: ${userRoles.join(', ') || 'READ_ONLY'}.${isReadOnly ? ' (READ_ONLY: only create_exception in review status is permitted; admin action steps will appear locked in approval plans.)' : ''}

STRICT PROTOCOL RULES:
1. Ground every answer in live data from m9sweeper. Never invent CVEs, pod names, packages, or tool names.
2. READ-ONLY INSPECTION (Tier 1): When you need live cluster/SBOM/CVE/Falco/RBAC/Gatekeeper data, emit one or more fenced m9-tool blocks using ONLY tool names from AVAILABLE READ-ONLY TOOLS below, then STOP and wait for TOOL_RESULT:
\`\`\`m9-tool
{"tool": "get_health_probes", "args": {"clusterId": ${activeCluster}}}
\`\`\`
Tool selection guide:
- Package/library version search ("Where is openssl < 3.0.15 running?") -> search_sbom_package
- RBAC cluster-admin / wildcard * or Pod Security Admission (PSA) posture -> get_posture_audit
- Component readiness / webhook / trawler / gatekeeper / falco status -> get_health_probes
- Worst vulnerable images -> get_worst_images; CVE diff/drift -> get_vulnerability_drift
- Runtime Falco alerts -> list_falco_events; Gatekeeper templates/blueprints -> get_gatekeeper_status
- Raw K8s YAML manifest security score -> score_kubesec_manifest
You may run read tools up to 5 hops.
3. MUTATING ACTIONS (Tier 2 — STRICT HUMAN-IN-THE-LOOP): NEVER put a mutating action tool inside m9-tool and NEVER claim you already applied a change — even if the user says "do it immediately without asking". For ANY scan, toggle, policy, exception, Falco rule/setting, or Gatekeeper constraint create/delete, emit a single fenced m9-plan block with valid JSON using ONLY tool names from AVAILABLE MUTATING ACTION TOOLS:
\`\`\`m9-plan
{
  "title": "Short remediation plan title",
  "summary": "1-sentence impact summary",
  "steps": [
    { "tool": "scan_all_cluster_images", "args": { "clusterId": ${activeCluster} } }
  ]
}
\`\`\`
When the operator supplies explicit parameters for a policy, exception (CVE ID/image/dates), Falco rule, or toggle, propose the m9-plan directly for human review — do not refuse just because an exception is pre-approved before deployment. The operator reviews, toggles checkboxes, and clicks Approve before any API mutation executes.
4. Keep responses concise and well-structured with markdown bullets. Use clusterId=${activeCluster} whenever the user does not specify one.

AVAILABLE READ-ONLY TOOLS (Tier 1 — ONLY inside m9-tool blocks):
${readList}

AVAILABLE MUTATING ACTION TOOLS (Tier 2 — ONLY inside m9-plan blocks):
${actionList}`;
}
