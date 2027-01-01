<script lang="ts">
	interface Props {
		severity: string;
		count?: number;
	}

	let { severity, count }: Props = $props();

	let badgeClass = $derived.by(() => {
		switch (severity.toUpperCase()) {
			case 'CRITICAL':
			case 'EMERGENCY':
			case 'ALERT':
				return 'badge-error';
			case 'HIGH':
			case 'MAJOR':
			case 'ERROR':
			case 'WARNING':
				return 'badge-warning';
			case 'MEDIUM':
			case 'NORMAL':
			case 'NOTICE':
				return 'badge-info';
			case 'LOW':
				return 'badge-neutral';
			default:
				return 'badge-ghost';
		}
	});
</script>

<span class="badge badge-sm font-semibold {badgeClass}">{count !== undefined ? count : severity.toUpperCase()}</span>
