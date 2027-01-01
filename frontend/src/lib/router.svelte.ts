/** Minimal zero-dependency History API router using Svelte 5 Runes. */
class Router {
	path = $state(typeof window !== 'undefined' ? window.location.pathname : '/');

	constructor() {
		if (typeof window !== 'undefined') {
			window.addEventListener('popstate', () => {
				this.path = window.location.pathname;
			});
		}
	}

	navigate(to: string, replace = false): void {
		if (typeof window === 'undefined' || to === this.path) return;
		if (replace) {
			window.history.replaceState({}, '', to);
		} else {
			window.history.pushState({}, '', to);
		}
		this.path = to;
	}
}

export const router = new Router();
