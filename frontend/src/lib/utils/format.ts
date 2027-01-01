const numberFmt = new Intl.NumberFormat('en-US');

export function formatCount(value: number): string {
	return numberFmt.format(value);
}

export function formatDateTime(iso: string | Date): string {
	const d = typeof iso === 'string' ? new Date(iso) : iso;
	if (Number.isNaN(d.getTime())) return '—';
	return new Intl.DateTimeFormat('en-US', {
		dateStyle: 'medium',
		timeStyle: 'short'
	}).format(d);
}

export const formatDate = formatDateTime;
