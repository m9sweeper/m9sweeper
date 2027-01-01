/**
 * Svelte 5 reactive authentication & RBAC helper store backed by `m9_session` HttpOnly cookies.
 */
import { apiRequest } from '../api/client';

export type Authority =
	| 'SUPER_ADMIN'
	| 'ADMIN'
	| 'READ_ONLY'
	| 'TRAWLER'
	| 'FALCO'
	| 'KUBE_BENCH'
	| 'KUBE_HUNTER';

export interface AuthUser {
	id: number;
	email: string;
	firstName: string;
	lastName: string;
	authorities: Authority[];
}

class AuthStore {
	user = $state<AuthUser | null>(null);
	initialized = $state(false);
	loading = $state(false);

	get isLoggedIn(): boolean {
		return this.user !== null;
	}

	get isSuperAdmin(): boolean {
		return this.hasAny(['SUPER_ADMIN']);
	}

	get isAdminOrAbove(): boolean {
		return this.hasAny(['SUPER_ADMIN', 'ADMIN']);
	}

	hasAny(roles: Authority[]): boolean {
		if (!this.user) return false;
		return this.user.authorities.some((r) => roles.includes(r));
	}

	hasRole(roles: string[]): boolean {
		if (!this.user) return false;
		return this.user.authorities.some((r) => roles.includes(r));
	}

	async bootstrap(): Promise<void> {
		this.loading = true;
		try {
			const res = await apiRequest<{ loggedIn: boolean; user: AuthUser | null }>('/auth/check-status');
			this.user = res.loggedIn ? res.user : null;
		} catch {
			this.user = null;
		} finally {
			this.initialized = true;
			this.loading = false;
		}
	}

	async loginLocal(email: string, password: string): Promise<void> {
		const res = await apiRequest<{ user: AuthUser }>('/auth/non-redirectable-login/local', {
			method: 'POST',
			body: JSON.stringify({ email, password })
		});
		this.user = res.user;
	}

	async logout(): Promise<void> {
		try {
			await apiRequest('/auth/logout', { method: 'POST' });
		} finally {
			this.user = null;
		}
	}
}

export const auth = new AuthStore();
