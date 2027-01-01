import { test, expect } from '@playwright/test';

const ADMIN_EMAIL = process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io';
const ADMIN_PASS = process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026';

test.describe('Live In-Cluster Kubernetes Workflows (K8s 1.31-1.38)', () => {
	test.beforeEach(async ({ page }) => {
		await page.goto('/public/login');
		await page.getByTestId('login-email').fill(ADMIN_EMAIL);
		await page.getByTestId('login-password').fill(ADMIN_PASS);
		await page.getByTestId('login-submit').click();
		await page.waitForURL('**/private/dashboard');
	});

	test('verifies live K8s-synced namespaces & pods from the cluster', async ({ page }) => {
		const nsResp = await page.request.get('/api/namespaces?clusterId=1');
		expect(nsResp.ok()).toBeTruthy();
		const namespaces = (await nsResp.json()) as Array<{ name: string }>;
		expect(namespaces.some((n) => n.name === 'm9sweeper-system' || n.name === 'kube-system')).toBeTruthy();

		const podsResp = await page.request.get('/api/k8s-pods?clusterId=1');
		expect(podsResp.ok()).toBeTruthy();
		const pods = (await podsResp.json()) as Array<{ name: string }>;
		expect(pods.length).toBeGreaterThan(0);
	});

	test('toggles Admission Webhook enforcement live: allow -> block 403 unscanned -> restore allow', async ({ page }) => {
		const review = {
			apiVersion: 'admission.k8s.io/v1',
			kind: 'AdmissionReview',
			request: {
				uid: 'live-k8s-enforce-uid',
				namespace: 'default',
				object: {
					metadata: { name: 'unscanned-e2e-pod' },
					spec: {
						containers: [{ name: 'app', image: 'docker.io/library/never-scanned-image:9.9.9' }]
					}
				}
			}
		};

		// Enable webhook enforcement
		const enableResp = await page.request.put('/api/clusters/1/activate-webhook', { data: { value: true } });
		expect(enableResp.ok()).toBeTruthy();

		// Unscanned image must now be blocked with 403
		const denyResp = await page.request.post('/api/clusters/1/validation', { data: review });
		expect(denyResp.ok()).toBeTruthy();
		const denyBody = await denyResp.json();
		expect(denyBody.response.allowed).toBe(false);
		expect(denyBody.response.status.code).toBe(403);

		// Restore disabled state so subsequent tests remain clean
		const disableResp = await page.request.put('/api/clusters/1/activate-webhook', { data: { value: false } });
		expect(disableResp.ok()).toBeTruthy();
	});

	test('ingests Falco event, kube-bench CIS report, and trivy-k8s pentest + verifies Prometheus gauges', async ({ page }) => {
		const falcoResp = await page.request.post('/api/falco/1/create', {
			data: {
				rule: 'Terminal shell in container',
				priority: 'Warning',
				output: 'A shell was spawned in a container (e2e)',
				output_fields: {
					'k8s.ns.name': 'm9sweeper-system',
					'k8s.pod.name': 'm9sweeper-dash',
					'container.image.repository': 'ghcr.io/m9sweeper/dash'
				}
			}
		});
		expect(falcoResp.ok()).toBeTruthy();

		const falcoCsv = await page.request.get('/api/falco/download?clusterId=1');
		expect(falcoCsv.ok()).toBeTruthy();
		expect(await falcoCsv.text()).toContain('Terminal shell in container');

		const kbResp = await page.request.post('/api/kube-bench/1', {
			data: { Totals: { total_pass: 42, total_fail: 2, total_warn: 5, total_info: 1 }, Controls: [] }
		});
		expect(kbResp.ok()).toBeTruthy();

		const ptResp = await page.request.post('/api/cluster-pentest/1', {
			data: { Resources: [] }
		});
		expect(ptResp.ok()).toBeTruthy();

		const metricsResp = await page.request.get('/api/metrics/environment');
		expect(metricsResp.ok()).toBeTruthy();
		const metricsText = await metricsResp.text();
		expect(metricsText).toContain('num_images_running');
		expect(metricsText).toContain('kube_bench_passed_tests');
		expect(metricsText).toContain('current_pod_compliance_percentage');
	});

	test('verifies Scanners CRUD, bulk scan-all, Trawler job claim/complete with CVEs, non-compliant admission block + events, Falco settings/silence, and audit report', async ({ page }) => {
		// 1. Standalone Scanners CRUD
		const policiesResp = await page.request.get('/api/policies');
		expect(policiesResp.ok()).toBeTruthy();
		const policies = (await policiesResp.json()) as Array<{ id: number }>;
		expect(policies.length).toBeGreaterThan(0);
		const policyId = policies[0].id;

		const createScanner = await page.request.post('/api/scanners', {
			data: {
				policyId,
				name: 'E2E Trivy Scanner',
				scannerType: 'TRIVY',
				enabled: true,
				required: true,
				vulnerabilitySettings: { fixableCritical: 0, unFixableCritical: 0 }
			}
		});
		expect(createScanner.ok()).toBeTruthy();
		const { id: scannerId } = (await createScanner.json()) as { id: number };

		const listScanners = await page.request.get(`/api/scanners/policy/${policyId}`);
		expect(listScanners.ok()).toBeTruthy();
		const scanners = (await listScanners.json()) as Array<{ id: number; name: string }>;
		expect(scanners.some((s) => s.id === scannerId && s.name === 'E2E Trivy Scanner')).toBeTruthy();

		const updateScanner = await page.request.put(`/api/scanners/${scannerId}`, {
			data: {
				policyId,
				name: 'E2E Trivy Scanner Updated',
				scannerType: 'TRIVY',
				enabled: true,
				required: false,
				vulnerabilitySettings: { fixableCritical: 0 }
			}
		});
		expect(updateScanner.ok()).toBeTruthy();

		const deleteScanner = await page.request.delete(`/api/scanners/${scannerId}`);
		expect(deleteScanner.ok()).toBeTruthy();

		// 2. Bulk Scan-All + Trawler claim -> heartbeat -> complete with CVE persistence
		const scanAllResp = await page.request.post('/api/clusters/1/images/scan-all');
		expect(scanAllResp.ok()).toBeTruthy();
		const scanAllBody = (await scanAllResp.json()) as { queued: number };
		expect(scanAllBody.queued).toBeGreaterThan(0);

		const claimResp = await page.request.post('/api/trawler/jobs/claim', {
			data: { workerId: 'e2e-trawler-worker' }
		});
		expect(claimResp.status()).toBe(200);
		const claimed = (await claimResp.json()) as { job: { id: string } };
		const jobId = claimed.job.id;

		const hbResp = await page.request.post(`/api/trawler/jobs/${jobId}/heartbeat`, {
			data: { workerId: 'e2e-trawler-worker' }
		});
		expect(hbResp.ok()).toBeTruthy();

		const completeResp = await page.request.post(`/api/trawler/jobs/${jobId}/complete`, {
			data: {
				workerId: 'e2e-trawler-worker',
				imageDigest: 'sha256:e2etestdigest',
				criticalIssues: 1,
				majorIssues: 2,
				mediumIssues: 0,
				lowIssues: 0,
				negligibleIssues: 0,
				summary: 'E2E Trivy scan completed',
				issues: [
					{
						cveId: 'CVE-2026-9999',
						severity: 'CRITICAL',
						packageName: 'openssl',
						installedVersion: '3.0.1',
						fixedVersion: '3.0.2',
						isFixable: true,
						description: 'E2E synthetic critical vulnerability',
						extraData: {}
					}
				],
				sbom: {
					format: 'cyclonedx',
					specVersion: '1.6',
					components: [
						{
							name: 'libexpat',
							version: '2.5.0-r0',
							purl: 'pkg:apk/alpine/libexpat@2.5.0-r0',
							componentType: 'library',
							license: 'MIT'
						}
					],
					rawSbom: {
						bomFormat: 'CycloneDX',
						specVersion: '1.6',
						components: [{ type: 'library', name: 'libexpat', version: '2.5.0-r0' }]
					}
				}
			}
		});
		expect(completeResp.ok()).toBeTruthy();
		const completedBody = (await completeResp.json()) as {
			imageId: number;
			scanResultId: number;
			issuesStored: number;
			sbomComponentsStored: number;
		};
		expect(completedBody.issuesStored).toBe(1);
		expect(completedBody.sbomComponentsStored).toBe(1);

		// Verify CycloneDX SBOM persistence, version-aware package search, and attachment download
		const sbomSearchHit = await page.request.get('/api/sbom/search?package=libexpat&ltVersion=2.6.0');
		expect(sbomSearchHit.ok()).toBeTruthy();
		const hitBody = (await sbomSearchHit.json()) as { totalMatches: number };
		expect(hitBody.totalMatches).toBeGreaterThanOrEqual(1);

		const sbomSearchMiss = await page.request.get('/api/sbom/search?package=libexpat&ltVersion=2.4.0');
		expect(sbomSearchMiss.ok()).toBeTruthy();
		const missBody = (await sbomSearchMiss.json()) as { totalMatches: number };
		expect(missBody.totalMatches).toBe(0);

		const sbomJsonResp = await page.request.get(`/api/clusters/1/images/${completedBody.imageId}/sbom`);
		expect(sbomJsonResp.ok()).toBeTruthy();
		const sbomJson = (await sbomJsonResp.json()) as { format: string; componentCount: number; bom: { bomFormat: string } };
		expect(sbomJson.format).toBe('cyclonedx');
		expect(sbomJson.componentCount).toBe(1);
		expect(sbomJson.bom.bomFormat).toBe('CycloneDX');

		const sbomDlResp = await page.request.get(`/api/clusters/1/images/${completedBody.imageId}/sbom?download=1`);
		expect(sbomDlResp.ok()).toBeTruthy();
		expect(sbomDlResp.headers()['content-type']).toContain('application/vnd.cyclonedx+json');
		expect(sbomDlResp.headers()['content-disposition']).toContain('attachment');

		// Verify RBAC & PSA Posture Audit API
		const postureResp = await page.request.get('/api/clusters/1/posture-audit');
		expect(postureResp.ok()).toBeTruthy();
		const postureBody = (await postureResp.json()) as {
			clusterId: number;
			summary: { total: number; rbacCount: number; psaCount: number };
			findings: Array<{ category: string }>;
		};
		expect(postureBody.clusterId).toBe(1);
		expect(postureBody.summary.total).toBeGreaterThanOrEqual(1);
		expect(postureBody.findings.length).toBe(postureBody.summary.total);

		const issuesResp = await page.request.get(`/api/images/scan/issues/${completedBody.scanResultId}`);
		expect(issuesResp.ok()).toBeTruthy();
		const issues = (await issuesResp.json()) as Array<{ cve: string; severity: string; packageName: string }>;
		expect(issues.some((i) => i.cve === 'CVE-2026-9999' && i.severity === 'CRITICAL' && i.packageName === 'openssl')).toBeTruthy();

		const issuesCsvResp = await page.request.get(`/api/images/scan/issues/${completedBody.scanResultId}/download`);
		expect(issuesCsvResp.ok()).toBeTruthy();
		expect(await issuesCsvResp.text()).toContain('CVE-2026-9999');

		// 3. Admission Webhook blocks scanned non-compliant image (3 critical CVEs) & records cluster_events
		await page.request.put('/api/clusters/1/activate-webhook', { data: { value: true } });
		const nonCompliantReview = {
			apiVersion: 'admission.k8s.io/v1',
			kind: 'AdmissionReview',
			request: {
				uid: 'live-non-compliant-uid',
				namespace: 'production',
				object: {
					metadata: { name: 'legacy-api-pod' },
					spec: {
						containers: [{ name: 'api', image: 'ghcr.io/demo/legacy-api:0.9.1' }]
					}
				}
			}
		};
		const blockResp = await page.request.post('/api/clusters/1/validation', { data: nonCompliantReview });
		expect(blockResp.ok()).toBeTruthy();
		const blockBody = await blockResp.json();
		expect(blockBody.response.allowed).toBe(false);
		expect(blockBody.response.status.code).toBe(403);
		expect(blockBody.response.status.message).toContain('non-compliant');

		const eventsResp = await page.request.get('/api/clusters/1/events');
		expect(eventsResp.ok()).toBeTruthy();
		const events = (await eventsResp.json()) as Array<{ type: string; description: string }>;
		expect(events.some((e) => e.type === 'admission_deny' && e.description.includes('non-compliant'))).toBeTruthy();
		await page.request.put('/api/clusters/1/activate-webhook', { data: { value: false } });

		// 4. Falco settings (JSONB severityLevel) + silence rule + alert throttle
		const saveFalco = await page.request.post('/api/falco/1/settings', {
			data: {
				sendNotificationAnomaly: true,
				anomalyFrequencyDays: 1,
				whoToNotify: 'custom',
				emailList: 'secops@m9sweeper.io',
				severityLevel: ['Emergency', 'Alert', 'Critical', 'Warning']
			}
		});
		expect(saveFalco.ok()).toBeTruthy();
		const getFalco = await page.request.get('/api/falco/1/findsetting');
		expect(getFalco.ok()).toBeTruthy();
		const falcoSettings = (await getFalco.json()) as { sendNotificationAnomaly: boolean; severityLevel: string[] };
		expect(falcoSettings.sendNotificationAnomaly).toBe(true);
		expect(falcoSettings.severityLevel).toContain('Critical');

		const silenceRule = await page.request.post('/api/falco/rules', {
			data: {
				action: 'silence',
				falcoRule: 'E2E Silenced Rule',
				image: '',
				allClusters: true,
				allNamespaces: true
			}
		});
		expect(silenceRule.ok()).toBeTruthy();
		const silencedEvent = await page.request.post('/api/falco/1/create', {
			data: {
				rule: 'E2E Silenced Rule',
				priority: 'Critical',
				output: 'Silenced alert test',
				output_fields: { 'k8s.ns.name': 'default', 'k8s.pod.name': 'test-pod', 'container.image.repository': 'nginx' }
			}
		});
		expect(silencedEvent.ok()).toBeTruthy();

		// 5. Printable 5-section Security Audit Report (both HTML & JSON)
		const reportHtmlResp = await page.request.get('/api/reports/security-audit-report?clusterId=1');
		expect(reportHtmlResp.ok()).toBeTruthy();
		const reportHtml = await reportHtmlResp.text();
		expect(reportHtml).toContain('m9sweeper Security Audit Report');
		expect(reportHtml).toContain('1. Image Vulnerability Summary');
		expect(reportHtml).toContain('2. Top Vulnerable Images');
		expect(reportHtml).toContain('3. Pod Compliance');
		expect(reportHtml).toContain('4. CIS Kubernetes Benchmark');
		expect(reportHtml).toContain('5. Runtime Security (Falco)');

		const reportJsonResp = await page.request.get('/api/reports/security-audit-report?clusterId=1&format=json');
		expect(reportJsonResp.ok()).toBeTruthy();
		const reportJson = (await reportJsonResp.json()) as {
			clusterId: number;
			images: { total: number };
			pods: { compliant: number };
		};
		expect(reportJson.clusterId).toBe(1);
		expect(reportJson.images.total).toBeGreaterThan(0);
	});
});
