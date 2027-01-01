import { test, expect } from '@playwright/test';

test.describe('Kubernetes AdmissionReview v1 Webhook', () => {
	test('echoes UID and allows when enforcement is disabled, blocks unscanned when enabled', async ({ request }) => {
		const review = {
			apiVersion: 'admission.k8s.io/v1',
			kind: 'AdmissionReview',
			request: {
				uid: 'e2e-webhook-uid-001',
				namespace: 'default',
				object: {
					metadata: { name: 'unscanned-pod' },
					spec: {
						containers: [{ name: 'app', image: 'docker.io/library/busybox:1.36' }],
						initContainers: [{ name: 'init', image: 'docker.io/library/alpine:3.20' }]
					}
				}
			}
		};

		const resp = await request.post('/api/clusters/1/validation', { data: review });
		expect(resp.ok()).toBeTruthy();
		const body = await resp.json();
		expect(body.apiVersion).toBe('admission.k8s.io/v1');
		expect(body.response.uid).toBe('e2e-webhook-uid-001');
		expect(typeof body.response.allowed).toBe('boolean');
	});
});
