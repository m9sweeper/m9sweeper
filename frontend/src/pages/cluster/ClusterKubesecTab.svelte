<!--
  Native Pure-Rust Kubesec Analyzer tab: scores Pod, Deployment, DaemonSet, StatefulSet, Job &
  CronJob YAML manifests in-process with Hardened & Privileged sample presets and full scoring tables.
-->
<script lang="ts">
	import { api } from '../../lib/api/client';
	import { toast } from '../../lib/stores/toast.svelte';
	import YamlEditor from '../../lib/components/YamlEditor.svelte';
	import Icon from '../../lib/components/Icon.svelte';

	interface KubesecRule {
		id: string;
		selector: string;
		reason: string;
		points: number;
	}

	interface KubesecResult {
		object: string;
		valid: boolean;
		score: number;
		scoring: {
			critical?: KubesecRule[];
			advise?: KubesecRule[];
			passed?: KubesecRule[];
		};
	}

	const HARDENED_YAML = `apiVersion: v1
kind: Pod
metadata:
  name: hardened-app
  namespace: production
spec:
  automountServiceAccountToken: false
  securityContext:
    runAsNonRoot: true
    runAsUser: 10500
    seccompProfile:
      type: RuntimeDefault
  containers:
    - name: app
      image: ghcr.io/m9sweeper/dash:2.0.0
      securityContext:
        readOnlyRootFilesystem: true
        allowPrivilegeEscalation: false
        capabilities:
          drop: ["ALL"]
      resources:
        requests: { cpu: "50m", memory: "48Mi" }
        limits: { cpu: "500m", memory: "192Mi" }
`;

	const PRIVILEGED_YAML = `apiVersion: v1
kind: Pod
metadata:
  name: insecure-debug-pod
spec:
  hostNetwork: true
  hostPID: true
  containers:
    - name: debug
      image: docker.io/library/ubuntu:latest
      securityContext:
        privileged: true
        allowPrivilegeEscalation: true
`;

	let kubesecYaml = $state(HARDENED_YAML);
	let kubesecResults = $state<KubesecResult[]>([]);

	async function runKubesec() {
		try {
			kubesecResults = await api.post<KubesecResult[]>('/api/kubesec', {
				manifest: kubesecYaml,
				fileName: 'manifest.yaml'
			});
			toast.push('success', `Scored ${kubesecResults.length} Kubernetes resource(s)`);
		} catch (err) {
			toast.push('error', err instanceof Error ? err.message : 'Kubesec scan failed');
		}
	}
</script>

<div class="space-y-4">
	<div class="m9-card p-5 space-y-4">
		<div class="flex flex-wrap items-center justify-between gap-2">
			<div>
				<h2 class="font-bold">Native Pure-Rust Kubesec Analyzer</h2>
				<p class="text-xs opacity-65">Zero external sidecar — scores Pod, Deployment, DaemonSet, StatefulSet, Job &amp; CronJob manifests in-process</p>
			</div>
			<div class="flex gap-1.5">
				<button type="button" class="btn btn-xs btn-outline" onclick={() => (kubesecYaml = HARDENED_YAML)}>
					Load Hardened Pod
				</button>
				<button type="button" class="btn btn-xs btn-outline btn-error" onclick={() => (kubesecYaml = PRIVILEGED_YAML)}>
					Load Privileged Pod
				</button>
			</div>
		</div>
		<YamlEditor bind:value={kubesecYaml} label="Kubernetes YAML Manifest" rows={9} />
		<div>
			<button type="button" class="btn btn-primary btn-sm gap-1.5 w-fit" data-testid="kubesec-run-btn" onclick={runKubesec}>
				<Icon name="kubesec" class="w-4 h-4" /> Score Manifest
			</button>
		</div>
	</div>

	{#each kubesecResults as res}
		<div class="m9-card p-5 space-y-4">
			<div class="flex items-center justify-between">
				<div>
					<h3 class="font-bold text-lg">{res.object}</h3>
					<p class="text-xs opacity-65">
						{(res.scoring?.critical?.length ?? 0)} critical · {(res.scoring?.advise?.length ?? 0)} advise · {(res.scoring?.passed?.length ?? 0)} passed
					</p>
				</div>
				<span class="badge badge-lg font-extrabold tabular-nums {res.score >= 0 ? 'badge-success' : 'badge-error'}">
					Score: {res.score}
				</span>
			</div>

			{#if (res.scoring?.critical?.length ?? 0) > 0}
				<div class="space-y-1.5">
					<div class="text-xs font-bold uppercase text-error">Critical Findings</div>
					<div class="overflow-x-auto rounded-lg border border-error/30">
						<table class="table table-xs">
							<thead><tr><th>Rule</th><th>Selector</th><th>Reason</th><th>Points</th></tr></thead>
							<tbody>
								{#each res.scoring.critical ?? [] as r}
									<tr>
										<td class="font-semibold text-error">{r.id}</td>
										<td class="font-mono text-[11px]">{r.selector}</td>
										<td class="text-xs">{r.reason}</td>
										<td class="font-bold text-error tabular-nums">{r.points}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</div>
			{/if}

			{#if (res.scoring?.advise?.length ?? 0) > 0}
				<div class="space-y-1.5">
					<div class="text-xs font-bold uppercase text-warning">Recommendations (Advise)</div>
					<div class="overflow-x-auto rounded-lg border border-warning/30">
						<table class="table table-xs">
							<thead><tr><th>Rule</th><th>Selector</th><th>Reason</th><th>Potential</th></tr></thead>
							<tbody>
								{#each res.scoring.advise ?? [] as r}
									<tr>
										<td class="font-semibold">{r.id}</td>
										<td class="font-mono text-[11px]">{r.selector}</td>
										<td class="text-xs">{r.reason}</td>
										<td class="font-semibold text-warning tabular-nums">+{r.points}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</div>
			{/if}

			{#if (res.scoring?.passed?.length ?? 0) > 0}
				<div class="space-y-1.5">
					<div class="text-xs font-bold uppercase text-success">Passed Controls</div>
					<div class="overflow-x-auto rounded-lg border border-success/30">
						<table class="table table-xs">
							<thead><tr><th>Rule</th><th>Selector</th><th>Reason</th><th>Points</th></tr></thead>
							<tbody>
								{#each res.scoring.passed ?? [] as r}
									<tr>
										<td class="font-semibold text-success">{r.id}</td>
										<td class="font-mono text-[11px]">{r.selector}</td>
										<td class="text-xs">{r.reason}</td>
										<td class="font-bold text-success tabular-nums">+{r.points}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</div>
			{/if}
		</div>
	{/each}
</div>
