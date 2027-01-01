import { router } from '../router.svelte';

export class ApiError extends Error {
	constructor(
		public readonly status: number,
		public readonly code: string,
		message: string
	) {
		super(message);
		this.name = 'ApiError';
	}
}

/**
 * Minimal typed fetch wrapper:
 * - Sends HttpOnly session cookie automatically (`credentials: 'include'`)
 * - Redirects to `/public/login` once on 401
 * - Never retries 403 Forbidden (prevents v1 infinite-loop regressions for READ_ONLY users)
 */
export async function apiRequest<T>(path: string, init: RequestInit = {}): Promise<T> {
	const headers = new Headers(init.headers);
	if (init.body && typeof init.body === 'string' && !headers.has('Content-Type')) {
		headers.set('Content-Type', 'application/json');
	}

	const resp = await fetch(path, {
		...init,
		headers,
		credentials: 'include'
	});

	if (resp.status === 401) {
		if (!router.path.startsWith('/public/')) {
			router.navigate('/public/login', true);
		}
		throw new ApiError(401, 'UNAUTHORIZED', 'Authentication required');
	}

	if (!resp.ok) {
		let code = 'HTTP_ERROR';
		let message = `Request failed (${resp.status})`;
		try {
			const data = (await resp.json()) as { error?: { code?: string; message?: string } };
			if (data.error?.code) code = data.error.code;
			if (data.error?.message) message = data.error.message;
		} catch {
			// non-JSON error body
		}
		throw new ApiError(resp.status, code, message);
	}

	if (resp.status === 204) {
		return undefined as T;
	}

	return (await resp.json()) as T;
}

export async function downloadFile(path: string, fallbackFilename: string): Promise<void> {
	const resp = await fetch(path, { credentials: 'include' });
	if (!resp.ok) {
		throw new ApiError(resp.status, 'DOWNLOAD_FAILED', `Download failed (${resp.status})`);
	}
	const blob = await resp.blob();
	const url = URL.createObjectURL(blob);
	const a = document.createElement('a');
	a.href = url;
	a.download = fallbackFilename;
	document.body.appendChild(a);
	a.click();
	a.remove();
	URL.revokeObjectURL(url);
}

export const api = {
	get: <T>(path: string) => apiRequest<T>(path),
	post: <T>(path: string, body?: unknown) =>
		apiRequest<T>(path, { method: 'POST', body: body !== undefined ? JSON.stringify(body) : undefined }),
	put: <T>(path: string, body?: unknown) =>
		apiRequest<T>(path, { method: 'PUT', body: body !== undefined ? JSON.stringify(body) : undefined }),
	del: <T>(path: string) => apiRequest<T>(path, { method: 'DELETE' })
};
