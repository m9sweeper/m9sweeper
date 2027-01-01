<script lang="ts">
	export type IconName =
		| 'shield'
		| 'dashboard'
		| 'cluster'
		| 'images'
		| 'pods'
		| 'gatekeeper'
		| 'kubesec'
		| 'falco'
		| 'bench'
		| 'pentest'
		| 'reports'
		| 'policy'
		| 'exception'
		| 'registry'
		| 'users'
		| 'sso'
		| 'key'
		| 'audit'
		| 'settings'
		| 'docs'
		| 'sun'
		| 'moon'
		| 'logout'
		| 'plus'
		| 'search'
		| 'download'
		| 'refresh'
		| 'check'
		| 'info'
		| 'user'
		| 'sparkle'
		| 'panel-right';

	interface Props {
		name: IconName;
		class?: string;
	}

	let { name, class: cls = 'w-4 h-4' }: Props = $props();

	const PATHS: Record<IconName, string> = {
		shield: 'M12 2L4 5v6c0 5.55 3.84 10.74 8 12 4.16-1.26 8-6.45 8-12V5l-8-3z',
		dashboard: 'M3 3h8v8H3V3zm10 0h8v5h-8V3zM3 13h8v8H3v-8zm10-3h8v11h-8V10z',
		cluster: 'M12 2L2 7l10 5 10-5-10-5zm0 11l-10-5v4l10 5 10-5V8l-10 5zm0 4l-10-5v4l10 5 10-5v-4l-10 5z',
		images: 'M21 16V8a2 2 0 00-1-1.73l-7-4a2 2 0 00-2 0l-7 4A2 2 0 003 8v8a2 2 0 001 1.73l7 4a2 2 0 002 0l7-4A2 2 0 0021 16z',
		pods: 'M4 6h16M4 12h16M4 18h16',
		gatekeeper: 'M12 3v18M5 8l7-5 7 5M5 16h14',
		kubesec: 'M13 2L3 14h7l-1 8 10-12h-7l1-8z',
		falco: 'M12 2c1 4 5 6 5 11a5 5 0 11-10 0c0-3 2-5 3-7 0 2 1 3 2 3 0-3 0-5 0-7z',
		bench: 'M9 11l3 3L22 4M21 12v7a2 2 0 01-2 2H5a2 2 0 01-2-2V5a2 2 0 012-2h11',
		pentest: 'M12 2a10 10 0 1010 10A10 10 0 0012 2zm0 4a6 6 0 11-6 6 6 6 0 016-6zm0 4a2 2 0 102 2 2 2 0 00-2-2z',
		reports: 'M4 19h16M7 16V9m5 7V5m5 11v-4',
		policy: 'M14 2H6a2 2 0 00-2 2v16a2 2 0 002 2h12a2 2 0 002-2V8l-6-6zm0 0v6h6M8 13h8M8 17h5',
		exception: 'M12 9v4m0 4h.01M10.29 3.86L1.82 18a2 2 0 001.71 3h16.94a2 2 0 001.71-3L13.71 3.86a2 2 0 00-3.42 0z',
		registry: 'M4 6c0-1.66 3.58-3 8-3s8 1.34 8 3-3.58 3-8 3-8-1.34-8-3zm0 6c0 1.66 3.58 3 8 3s8-1.34 8-3M4 6v12c0 1.66 3.58 3 8 3s8-1.34 8-3V6',
		users: 'M17 21v-2a4 4 0 00-4-4H5a4 4 0 00-4 4v2m8-10a4 4 0 100-8 4 4 0 000 8zm13 10v-2a4 4 0 00-3-3.87M16 3.13a4 4 0 010 7.75',
		sso: 'M12 11c1.66 0 3-1.34 3-3V6a3 3 0 10-6 0v2c0 1.66 1.34 3 3 3zm-7 0h14a2 2 0 012 2v7a2 2 0 01-2 2H5a2 2 0 01-2-2v-7a2 2 0 012-2z',
		key: 'M21 2l-2 2m-7.61 7.61a5.5 5.5 0 11-7.778 7.778 5.5 5.5 0 017.777-7.777zm0 0L15.5 7.5m0 0l3 3L22 7l-3-3m-3.5 3.5L19 4',
		audit: 'M9 5H7a2 2 0 00-2 2v12a2 2 0 002 2h10a2 2 0 002-2V7a2 2 0 00-2-2h-2M9 5a2 2 0 002 2h2a2 2 0 002-2M9 5a2 2 0 012-2h2a2 2 0 012 2',
		settings: 'M12 15a3 3 0 100-6 3 3 0 000 6zm7.4-2.1a1.65 1.65 0 00.33 1.82l.06.06a2 2 0 01-2.83 2.83l-.06-.06a1.65 1.65 0 00-1.82-.33 1.65 1.65 0 00-1 1.51V21a2 2 0 01-4 0v-.09a1.65 1.65 0 00-1-1.51 1.65 1.65 0 00-1.82.33l-.06.06a2 2 0 01-2.83-2.83l.06-.06a1.65 1.65 0 00.33-1.82 1.65 1.65 0 00-1.51-1H3a2 2 0 010-4h.09a1.65 1.65 0 001.51-1 1.65 1.65 0 00-.33-1.82l-.06-.06a2 2 0 012.83-2.83l.06.06a1.65 1.65 0 001.82.33h.08a1.65 1.65 0 001-1.51V3a2 2 0 014 0v.09a1.65 1.65 0 001 1.51 1.65 1.65 0 001.82-.33l.06-.06a2 2 0 012.83 2.83l-.06.06a1.65 1.65 0 00-.33 1.82v.08a1.65 1.65 0 001.51 1H21a2 2 0 010 4h-.09a1.65 1.65 0 00-1.51 1z',
		docs: 'M4 19.5A2.5 2.5 0 016.5 17H20M4 19.5V5a2 2 0 012-2h14v18H6.5A2.5 2.5 0 014 19.5z',
		sun: 'M12 3v2m0 14v2M4.22 4.22l1.42 1.42m12.72 12.72l1.42 1.42M3 12h2m14 0h2M4.22 19.78l1.42-1.42M18.36 5.64l1.42-1.42M12 8a4 4 0 100 8 4 4 0 000-8z',
		moon: 'M21 12.79A9 9 0 1111.21 3 7 7 0 0021 12.79z',
		logout: 'M9 21H5a2 2 0 01-2-2V5a2 2 0 012-2h4m7 14l5-5-5-5m5 5H9',
		plus: 'M12 5v14M5 12h14',
		search: 'M21 21l-4.35-4.35M11 19a8 8 0 100-16 8 8 0 000 16z',
		download: 'M21 15v4a2 2 0 01-2 2H5a2 2 0 01-2-2v-4m4-5l5 5 5-5m-5 5V3',
		refresh: 'M23 4v6h-6M1 20v-6h6M3.51 9a9 9 0 0114.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0020.49 15',
		check: 'M20 6L9 17l-5-5',
		info: 'M12 22a10 10 0 100-20 10 10 0 000 20zm0-14v.01M12 12v4',
		user: 'M20 21v-2a4 4 0 00-4-4H8a4 4 0 00-4 4v2m8-10a4 4 0 100-8 4 4 0 000 8z',
		sparkle: 'M12 2l2.2 6.8L21 11l-6.8 2.2L12 20l-2.2-6.8L3 11l6.8-2.2L12 2z',
		'panel-right': 'M3 5a2 2 0 012-2h14a2 2 0 012 2v14a2 2 0 01-2 2H5a2 2 0 01-2-2V5zm12-2v18'
	};
</script>

<svg
	viewBox="0 0 24 24"
	fill="none"
	stroke="currentColor"
	stroke-width="1.8"
	stroke-linecap="round"
	stroke-linejoin="round"
	class={cls}
	aria-hidden="true"
>
	<path d={PATHS[name]} />
</svg>
