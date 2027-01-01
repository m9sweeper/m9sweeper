<!--
  Cluster Images tab: cross-cluster CycloneDX SBOM package search ("Where is package X running?"),
  tracked image inventory, Scan All / single-image queue, and Image Scan Detail & CVE/SBOM Export modal.
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import { copilot } from '../../lib/stores/copilot.svelte';
	import RoleGate from '../../lib/components/RoleGate.svelte';
	import SeverityBadge from '../../lib/components/SeverityBadge.svelte';
	import Modal from '../../lib/components/Modal.svelte';
	import Icon from '../../lib/components/Icon.svelte';

	interface Props {
		clusterId: number;
	}

	let { clusterId }: Props = $props();

	let images = $state<Array<Record<string, unknown>>>([]);
	let imageSearch = $state('');
	let runningOnly = $state(false);
	let newImageRef = $state('');
	let selectedImageDetail = $state<Record<string, unknown> | null>(null);
	let selectedImageIssues = $state<Array<Record<string, unknown>>>([]);
	let selectedScanResultId = $state<number | null>(null);

	// CycloneDX SBOM package search state
	let sbomPackageQuery = $state('');
	let sbomLtVersion = $state('');
	let sbomRunningOnly = $state(false);
	let sbomSearching = $state(false);
	let sbomResults = $state<{
		totalMatches: number;
		matches: Array<Record<string, unknown>>;
	} | null>(null);

	let filteredImages = $derived(
		images.filter((img) => {
			if (runningOnly && !img.runningInCluster) return false;
			if (imageSearch.trim()) {
				const ref = `${img.url}/${img.name}:${img.tag}`.toLowerCase();
				if (!ref.includes(imageSearch.trim().toLowerCase())) return false;
			}
			return true;
		})
	);

	async function load(cid: number) {
		try {
			images = await api.get<Array<Record<string, unknown>>>(`/api/clusters/${cid}/images`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Failed to load images');
		}
	}

	$effect(() => {
		void load(clusterId);
	});

	$effect(() => {
		const onRefresh = () => void load(clusterId);
		window.addEventListener('m9:refresh', onRefresh);
		return () => window.removeEventListener('m9:refresh', onRefresh);
	});

	async function addImage(e: Event) {
		e.preventDefault();
		const [repoPart, tag = 'latest'] = newImageRef.trim().split(':');
		const segments = repoPart.split('/');
		const url = segments.length > 2 ? segments[0] : 'docker.io';
		const name = segments.length > 2 ? segments.slice(1).join('/') : repoPart;
		await api.post(`/api/clusters/${clusterId}/images`, { url, name, tag });
		newImageRef = '';
		toast.push('success', 'Image queued for Trivy scan');
		await load(clusterId);
	}

	async function rescanImage(imageId: number) {
		await api.post(`/api/clusters/${clusterId}/images/${imageId}/rescan`);
		toast.push('success', 'Rescan queued');
		await load(clusterId);
	}

	async function scanAllImages() {
		try {
			const res = await api.post<{ queued: number }>(`/api/clusters/${clusterId}/images/scan-all`);
			toast.push('success', `Queued ${res.queued} image(s) for Trivy scan`);
			await load(clusterId);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Bulk scan failed');
		}
	}

	async function runSbomSearch(e?: Event) {
		e?.preventDefault();
		const pkg = sbomPackageQuery.trim();
		if (!pkg) {
			toast.push('error', 'Enter a package name (e.g. openssl)');
			return;
		}
		sbomSearching = true;
		try {
			const params = new URLSearchParams({ package: pkg });
			if (sbomLtVersion.trim()) params.set('ltVersion', sbomLtVersion.trim());
			if (sbomRunningOnly) params.set('runningOnly', 'true');
			sbomResults = await api.get<{
				totalMatches: number;
				matches: Array<Record<string, unknown>>;
			}>(`/api/sbom/search?${params.toString()}`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'SBOM package search failed');
		} finally {
			sbomSearching = false;
		}
	}

	async function openImageDetail(imageId: number) {
		selectedImageIssues = [];
		selectedScanResultId = null;
		const detail = await api.get<Record<string, unknown>>(`/api/clusters/${clusterId}/images/${imageId}`);
		selectedImageDetail = detail;
		const results = (detail.scanResults as Array<Record<string, unknown>> | undefined) ?? [];
		if (results.length > 0 && results[0].id) {
			selectedScanResultId = Number(results[0].id);
			selectedImageIssues = await api
				.get<Array<Record<string, unknown>>>(`/api/images/scan/issues/${selectedScanResultId}`)
				.catch(() => []);
		}
	}
</script>

<div class="flex flex-wrap items-center justify-between gap-3">
	<div class="flex flex-wrap items-center gap-2">
		<label class="input input-bordered input-sm flex items-center gap-2 w-56">
			<Icon name="search" class="w-3.5 h-3.5 opacity-60" />
			<input type="search" placeholder="Filter images..." class="grow" bind:value={imageSearch} />
		</label>
		<label class="label cursor-pointer gap-2 text-xs">
			<input type="checkbox" class="checkbox checkbox-xs" bind:checked={runningOnly} />
			Running only
		</label>
	</div>
	<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
		<div class="flex flex-wrap items-center gap-2">
			<button
				type="button"
				class="btn btn-outline btn-sm gap-1.5"
				data-testid="scan-all-btn"
				onclick={scanAllImages}
			>
				<Icon name="refresh" class="w-3.5 h-3.5" /> Scan All
			</button>
			<form class="flex gap-2" onsubmit={addImage}>
				<input
					class="input input-bordered input-sm w-64"
					placeholder="Add image (e.g. docker.io/library/nginx:1.27)"
					bind:value={newImageRef}
					required
				/>
				<button type="submit" class="btn btn-primary btn-sm">+ Queue Scan</button>
			</form>
		</div>
	</RoleGate>
</div>

<!-- SBOM (CycloneDX) Cross-Cluster Package Search -->
<div class="m9-card p-4 space-y-3" data-testid="sbom-search-card">
	<div class="flex flex-wrap items-center justify-between gap-2">
		<div>
			<h2 class="font-bold text-sm">CycloneDX SBOM Inventory — &ldquo;Where is Package X Running?&rdquo;</h2>
			<p class="text-xs opacity-65">Search libraries captured by <code>m9-trawler</code> across all clusters (e.g. <code>openssl</code> &lt; <code>3.0.15</code>)</p>
		</div>
		<button
			type="button"
			class="btn btn-outline btn-primary btn-xs gap-1"
			onclick={() =>
				copilot.openWithPrompt(
					`Search SBOMs across clusters for ${sbomPackageQuery.trim() || 'openssl'}${sbomLtVersion.trim() ? ` < ${sbomLtVersion.trim()}` : ' < 3.0.15'} using search_sbom_package and tell me which pods and images are impacted.`,
					true
				)}
		>
			<Icon name="sparkle" class="w-3.5 h-3.5" /> Ask AI
		</button>
	</div>
	<form class="flex flex-wrap items-center gap-2" onsubmit={runSbomSearch}>
		<input
			type="text"
			class="input input-bordered input-sm w-48"
			data-testid="sbom-package-input"
			placeholder="Package (e.g. openssl)"
			bind:value={sbomPackageQuery}
			required
		/>
		<input
			type="text"
			class="input input-bordered input-sm w-40"
			data-testid="sbom-version-input"
			placeholder="< Version (e.g. 3.0.15)"
			bind:value={sbomLtVersion}
		/>
		<label class="label cursor-pointer gap-1.5 text-xs">
			<input type="checkbox" class="checkbox checkbox-xs" bind:checked={sbomRunningOnly} />
			Running only
		</label>
		<button
			type="submit"
			class="btn btn-secondary btn-sm gap-1.5"
			data-testid="sbom-search-btn"
			disabled={sbomSearching}
		>
			<Icon name="search" class="w-3.5 h-3.5" /> {sbomSearching ? 'Searching...' : 'Search SBOMs'}
		</button>
	</form>

	{#if sbomResults}
		<div class="space-y-2" data-testid="sbom-search-results">
			<div class="text-xs font-semibold opacity-75">
				Found <strong>{sbomResults.totalMatches}</strong> matching image component(s)
			</div>
			{#if sbomResults.matches.length > 0}
				<div class="overflow-x-auto rounded-lg border border-base-300/80">
					<table class="table table-xs table-zebra">
						<thead>
							<tr>
								<th>Cluster</th>
								<th>Image</th>
								<th>Package &amp; Version</th>
								<th>License / PURL</th>
								<th>Running Pods</th>
								<th>SBOM</th>
							</tr>
						</thead>
						<tbody>
							{#each sbomResults.matches as m}
								<tr>
									<td class="text-xs font-medium">{m.clusterName}</td>
									<td class="font-mono text-xs">
										{m.imageRef}
										{#if m.runningInCluster}
											<span class="badge badge-success badge-soft badge-xs ml-1">Running</span>
										{/if}
									</td>
									<td class="font-mono text-xs font-semibold">
										{m.packageName}@<span class="text-warning">{m.installedVersion}</span>
									</td>
									<td class="font-mono text-[11px] opacity-75 max-w-[220px] truncate" title={String(m.purl ?? '')}>
										{m.license || '—'} · {m.purl || '—'}
									</td>
									<td class="font-mono text-[11px]">
										{Array.isArray(m.pods) && m.pods.length > 0 ? (m.pods as string[]).join(', ') : '—'}
									</td>
									<td>
										<a
											href={`/api/clusters/${m.clusterId}/images/${m.imageId}/sbom?download=1`}
											class="btn btn-ghost btn-xs gap-1"
										>
											<Icon name="download" class="w-3 h-3" /> CycloneDX
										</a>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{:else}
				<p class="text-xs opacity-65">No images matched that package/version query.</p>
			{/if}
		</div>
	{/if}
</div>

<div class="m9-card overflow-x-auto">
	<table class="table table-sm table-zebra">
		<thead>
			<tr>
				<th>Image Reference</th>
				<th>Status</th>
				<th>SBOM</th>
				<th>Critical</th>
				<th>High</th>
				<th>Medium</th>
				<th>Low</th>
				<th>Actions</th>
			</tr>
		</thead>
		<tbody>
			{#each filteredImages as img}
				<tr>
					<td class="font-mono text-xs font-medium">{img.url}/{img.name}:{img.tag}</td>
					<td>
						{#if img.scanQueued}
							<span class="badge badge-info badge-soft badge-xs">Queued</span>
						{:else}
							<span class="badge badge-success badge-soft badge-xs">Scanned</span>
						{/if}
					</td>
					<td>
						{#if Number(img.sbomComponentCount ?? 0) > 0}
							<a
								href={`/api/clusters/${clusterId}/images/${img.id}/sbom?download=1`}
								class="badge badge-primary badge-soft badge-xs hover:badge-primary"
								title="Download CycloneDX SBOM JSON"
							>
								{img.sbomComponentCount} pkgs
							</a>
						{:else}
							<span class="text-xs opacity-40">—</span>
						{/if}
					</td>
					<td><SeverityBadge severity="CRITICAL" count={Number(img.criticalIssues ?? 0)} /></td>
					<td><SeverityBadge severity="HIGH" count={Number(img.majorIssues ?? 0)} /></td>
					<td><SeverityBadge severity="MEDIUM" count={Number(img.mediumIssues ?? 0)} /></td>
					<td><SeverityBadge severity="LOW" count={Number(img.lowIssues ?? 0)} /></td>
					<td class="flex gap-1">
						<button type="button" class="btn btn-ghost btn-xs" onclick={() => openImageDetail(Number(img.id))}>
							Inspect
						</button>
						<RoleGate allowed={['SUPER_ADMIN', 'ADMIN']}>
							<button type="button" class="btn btn-ghost btn-xs" onclick={() => rescanImage(Number(img.id))}>
								<Icon name="refresh" class="w-3 h-3" /> Rescan
							</button>
						</RoleGate>
					</td>
				</tr>
			{/each}
		</tbody>
	</table>
</div>

<!-- Image Scan Detail Modal -->
<Modal open={selectedImageDetail !== null} title="Image Scan Details & CVEs" onclose={() => (selectedImageDetail = null)}>
	{#if selectedImageDetail}
		<div class="space-y-3 text-xs">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<div class="font-mono font-semibold">{selectedImageDetail.url}/{selectedImageDetail.name}:{selectedImageDetail.tag}</div>
				<div class="flex items-center gap-1.5">
					<button
						type="button"
						class="btn btn-outline btn-primary btn-xs gap-1"
						onclick={() => {
							const ref = `${selectedImageDetail?.url}/${selectedImageDetail?.name}:${selectedImageDetail?.tag}`;
							selectedImageDetail = null;
							copilot.openWithPrompt(
								`Analyze CVEs for image ${ref} in cluster #${clusterId} and propose a remediation or exception plan.`,
								true
							);
						}}
					>
						<Icon name="sparkle" class="w-3 h-3" /> Ask AI
					</button>
					{#if Number(selectedImageDetail.sbomComponentCount ?? 0) > 0}
						<a
							href={`/api/clusters/${clusterId}/images/${selectedImageDetail.id}/sbom?download=1`}
							class="btn btn-outline btn-secondary btn-xs gap-1"
							data-testid="export-sbom-btn"
						>
							<Icon name="download" class="w-3 h-3" /> Export CycloneDX SBOM ({selectedImageDetail.sbomComponentCount})
						</a>
					{/if}
					{#if selectedScanResultId}
						<a href={`/api/images/scan/issues/${selectedScanResultId}/download`} class="btn btn-outline btn-xs gap-1">
							<Icon name="download" class="w-3 h-3" /> Export CVEs CSV
						</a>
					{/if}
				</div>
			</div>
			<div class="flex gap-2">
				<SeverityBadge severity="CRITICAL" count={Number(selectedImageDetail.criticalIssues ?? 0)} />
				<SeverityBadge severity="HIGH" count={Number(selectedImageDetail.majorIssues ?? 0)} />
				<SeverityBadge severity="MEDIUM" count={Number(selectedImageDetail.mediumIssues ?? 0)} />
				<SeverityBadge severity="LOW" count={Number(selectedImageDetail.lowIssues ?? 0)} />
			</div>
			{#if selectedImageIssues.length > 0}
				<div class="overflow-x-auto max-h-64 rounded-lg border border-base-300">
					<table class="table table-xs table-zebra">
						<thead><tr><th>CVE</th><th>Severity</th><th>Package</th><th>Installed</th><th>Fixed</th></tr></thead>
						<tbody>
							{#each selectedImageIssues as iss}
								<tr>
									<td class="font-mono font-semibold">{iss.cve}</td>
									<td><SeverityBadge severity={String(iss.severity ?? 'LOW')} /></td>
									<td class="font-mono">{iss.packageName}</td>
									<td class="font-mono opacity-75">{iss.installedVersion}</td>
									<td class="font-mono text-success">{iss.fixedVersion || '—'}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{:else}
				<p class="opacity-65">No individual CVE rows recorded for the latest scan.</p>
			{/if}
		</div>
	{/if}
</Modal>
