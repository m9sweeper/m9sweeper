export type ToastKind = 'info' | 'success' | 'warning' | 'error';

export interface ToastItem {
	id: number;
	kind: ToastKind;
	message: string;
}

class ToastStore {
	items = $state<ToastItem[]>([]);
	private nextId = 1;

	push(kind: ToastKind, message: string, timeoutMs = 4500): void {
		const id = this.nextId++;
		this.items = [...this.items, { id, kind, message }];
		if (typeof window !== 'undefined') {
			window.setTimeout(() => this.dismiss(id), timeoutMs);
		}
	}

	dismiss(id: number): void {
		this.items = this.items.filter((t) => t.id !== id);
	}
}

export const toasts = new ToastStore();
export const toast = toasts;
