<script lang="ts">
	interface Props {
		value: string;
		label?: string;
		rows?: number;
		readonly?: boolean;
		onchange?: (val: string) => void;
	}

	let { value = $bindable(), label = 'YAML Manifest', rows = 12, readonly = false, onchange }: Props = $props();

	function handleKeydown(e: KeyboardEvent) {
		if (e.key === 'Tab' && !readonly) {
			e.preventDefault();
			const el = e.currentTarget as HTMLTextAreaElement;
			const start = el.selectionStart;
			const end = el.selectionEnd;
			value = value.slice(0, start) + '  ' + value.slice(end);
			onchange?.(value);
			queueMicrotask(() => {
				el.selectionStart = el.selectionEnd = start + 2;
			});
		}
	}
</script>

<div class="form-control w-full">
	<div class="flex items-center justify-between mb-1">
		<span class="label-text text-xs font-semibold opacity-80">{label}</span>
		<button
			type="button"
			class="btn btn-ghost btn-xs"
			onclick={() => navigator.clipboard?.writeText(value)}
		>
			Copy
		</button>
	</div>
	<textarea
		class="textarea textarea-bordered font-mono text-xs leading-5 w-full"
		{rows}
		{readonly}
		bind:value
		oninput={() => onchange?.(value)}
		onkeydown={handleKeydown}
		spellcheck="false"
	></textarea>
</div>
