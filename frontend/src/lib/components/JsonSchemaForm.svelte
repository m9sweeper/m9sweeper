<script lang="ts">
	/** Zero-dependency recursive JSON-Schema form renderer for OPA Gatekeeper Constraint parameters. */
	interface SchemaNode {
		type?: string;
		description?: string;
		enum?: string[];
		properties?: Record<string, SchemaNode>;
		items?: SchemaNode;
	}

	interface Props {
		schema: SchemaNode;
		value: Record<string, unknown>;
		onchange?: (next: Record<string, unknown>) => void;
	}

	let { schema, value = $bindable({}), onchange }: Props = $props();

	function setField(key: string, nextVal: unknown) {
		value = { ...value, [key]: nextVal };
		onchange?.(value);
	}
</script>

<div class="space-y-3" data-testid="json-schema-form">
	{#each Object.entries(schema.properties ?? {}) as [key, prop]}
		<div class="form-control">
			<label class="label py-1" for={`jsf-${key}`}>
				<span class="label-text font-medium">{key}</span>
				{#if prop.description}
					<span class="label-text-alt opacity-60">{prop.description}</span>
				{/if}
			</label>

			{#if prop.enum && prop.enum.length > 0}
				<select
					id={`jsf-${key}`}
					class="select select-bordered select-sm"
					value={String(value[key] ?? prop.enum[0])}
					onchange={(e) => setField(key, e.currentTarget.value)}
				>
					{#each prop.enum as opt}
						<option value={opt}>{opt}</option>
					{/each}
				</select>
			{:else if prop.type === 'boolean'}
				<input
					id={`jsf-${key}`}
					type="checkbox"
					class="toggle toggle-primary toggle-sm"
					checked={Boolean(value[key])}
					onchange={(e) => setField(key, e.currentTarget.checked)}
				/>
			{:else if prop.type === 'integer' || prop.type === 'number'}
				<input
					id={`jsf-${key}`}
					type="number"
					class="input input-bordered input-sm"
					value={Number(value[key] ?? 0)}
					oninput={(e) => setField(key, Number(e.currentTarget.value))}
				/>
			{:else if prop.type === 'array'}
				<input
					id={`jsf-${key}`}
					type="text"
					class="input input-bordered input-sm"
					placeholder="Comma-separated values"
					value={Array.isArray(value[key]) ? (value[key] as string[]).join(', ') : ''}
					oninput={(e) =>
						setField(
							key,
							e.currentTarget.value
								.split(',')
								.map((s) => s.trim())
								.filter(Boolean)
						)}
				/>
			{:else}
				<input
					id={`jsf-${key}`}
					type="text"
					class="input input-bordered input-sm"
					value={String(value[key] ?? '')}
					oninput={(e) => setField(key, e.currentTarget.value)}
				/>
			{/if}
		</div>
	{/each}
</div>
