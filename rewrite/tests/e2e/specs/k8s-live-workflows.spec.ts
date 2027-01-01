import { test, expect } from '@playwright/test';

const ADMIN_EMAIL = process.env.M9_ADMIN_EMAIL ?? 'super.admin@m9sweeper.io';
const ADMIN_PASS = process.env.M9_ADMIN_PASS ?? 'ChangeMeImmediately!2026';

test.describe('Live In-Cluster Kubernetes Workflows (k3s 1.34-1.37)', () => {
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
});
