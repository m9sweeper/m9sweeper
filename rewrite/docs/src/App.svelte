<script lang="ts">
	import { DOC_GUIDES, type DocGuide } from './content/guides';

	let query = $state('');
	let activeId = $state(DOC_GUIDES[0].id);

	let filtered = $derived.by(() => {
		const q = query.trim().toLowerCase();
		if (!q) return DOC_GUIDES;
		return DOC_GUIDES.filter(
			(g) =>
				g.title.toLowerCase().includes(q) ||
				g.category.toLowerCase().includes(q) ||
				g.summary.toLowerCase().includes(q) ||
				g.body.toLowerCase().includes(q)
		);
	});

	let activeGuide = $derived<DocGuide>(
		DOC_GUIDES.find((g) => g.id === activeId) ?? DOC_GUIDES[0]
	);
</script>

<div class="min-h-screen bg-base-200 text-base-content flex flex-col">
	<header class="navbar bg-base-100 border-b border-base-300 px-4">
		<div class="flex-1 gap-3">
			<span class="font-bold text-lg">m9sweeper v2 Docs</span>
			<span class="badge badge-primary badge-sm">K8s 1.31–1.38</span>
			<span class="badge badge-outline badge-sm">{DOC_GUIDES.length} Guides</span>
		</div>
		<div class="flex-none gap-2">
			<input
				type="search"
				class="input input-bordered input-sm w-56"
				placeholder="Search docs..."
				bind:value={query}
			/>
			<a href="/doc/" class="btn btn-ghost btn-sm">OpenAPI</a>
			<a href="/" class="btn btn-primary btn-sm">Open App</a>
		</div>
	</header>

	<div class="flex-1 max-w-7xl w-full mx-auto grid grid-cols-1 md:grid-cols-4 gap-6 p-6">
		<aside class="md:col-span-1 bg-base-100 rounded-box border border-base-300 p-3 h-fit max-h-[80vh] overflow-y-auto">
			<ul class="menu menu-sm gap-1">
				{#each filtered as guide}
					<li>
						<button
							type="button"
							class={activeGuide.id === guide.id ? 'active font-semibold' : ''}
							onclick={() => (activeId = guide.id)}
						>
							<span class="text-[10px] uppercase opacity-60 block">{guide.category}</span>
							<span>{guide.title}</span>
						</button>
					</li>
				{/each}
			</ul>
		</aside>

		<main class="md:col-span-3 bg-base-100 rounded-box border border-base-300 p-6 space-y-4">
			<div class="badge badge-outline badge-sm">{activeGuide.category}</div>
			<h1 class="text-3xl font-bold">{activeGuide.title}</h1>
			<p class="text-base opacity-80">{activeGuide.summary}</p>
			<div class="divider"></div>
			<p class="leading-relaxed whitespace-pre-line">{activeGuide.body}</p>
		</main>
	</div>
</div>
