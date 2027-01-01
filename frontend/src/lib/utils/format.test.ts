import { describe, expect, it } from 'vitest';
import { formatCount, formatDateTime } from './format';

describe('format utils', () => {
	it('formats integer counts with locale separators', () => {
		expect(formatCount(0)).toBe('0');
		expect(formatCount(12345)).toBe('12,345');
	});

	it('handles invalid date strings safely', () => {
		expect(formatDateTime('not-a-date')).toBe('—');
		expect(formatDateTime('2026-12-31T12:00:00Z')).not.toBe('—');
	});
});
