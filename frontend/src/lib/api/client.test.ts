import { describe, expect, it, vi, afterEach } from 'vitest';

const navigateMock = vi.fn();
vi.mock('../router.svelte', () => ({
	router: {
		path: '/private/dashboard',
		navigate: (...args: unknown[]) => navigateMock(...args)
	}
}));

import { ApiError, api } from './client';

afterEach(() => {
	vi.restoreAllMocks();
	navigateMock.mockReset();
});

describe('api client', () => {
	it('throws ApiError on 403 without retrying or redirecting (prevents v1 READ_ONLY loop)', async () => {
		const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue(
			new Response(JSON.stringify({ error: { code: 'FORBIDDEN', message: 'Admins only' } }), {
				status: 403,
				headers: { 'Content-Type': 'application/json' }
			})
		);

		await expect(api.get('/api/users')).rejects.toThrow(ApiError);
		expect(fetchSpy).toHaveBeenCalledTimes(1);
		expect(navigateMock).not.toHaveBeenCalled();
	});

	it('redirects once to /public/login on 401 Unauthorized', async () => {
		vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(null, { status: 401 }));
		await expect(api.get('/api/clusters')).rejects.toThrow(ApiError);
		expect(navigateMock).toHaveBeenCalledWith('/public/login', true);
	});

	it('returns undefined on 204 No Content', async () => {
		vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(null, { status: 204 }));
		const res = await api.post('/api/trawler/jobs/claim', { workerId: 'w1' });
		expect(res).toBeUndefined();
	});
});
