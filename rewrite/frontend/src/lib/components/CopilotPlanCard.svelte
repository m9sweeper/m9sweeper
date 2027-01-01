<script lang="ts">
	import type { ActionPlan } from '../ai/types';
	import { copilot } from '../stores/copilot.svelte';

	interface Props {
		turnId: string;
		plan: ActionPlan;
	}

	let { turnId, plan }: Props = $props();

	let selectedCount = $derived(plan.steps.filter((s) => s.checked && s.authorized).length);

	const RISK_BADGE: Record<string, string> = {
		low: 'badge-info badge-soft',
		medium: 'badge-warning badge-soft',
		high: 'badge-error badge-soft'
	};

	const STATUS_LABEL: Record<string, string> = {
		awaiting_approval: 'Awaiting Approval',
		executing: 'Executing...',
		completed: 'Completed',
		rejected: 'Rejected',
		aborted: 'Aborted'
	};
</script>

<div
	class="rounded-xl border border-base-300 bg-base-100 p-3.5 space-y-3 shadow-xs"
	data-testid="copilot-plan-card"
>
	<div class="space-y-1">
		<div class="flex flex-wrap items-center justify-between gap-2">
			<div class="font-bold text-xs tracking-tight">{plan.title}</div>
			<span class="badge badge-xs font-semibold {RISK_BADGE[plan.risk] ?? 'badge-ghost'}">
				{plan.risk.toUpperCase()} RISK · {STATUS_LABEL[plan.status] ?? plan.status}
			</span>
		</div>
		{#if plan.summary}
			<p class="text-[11px] opacity-70">{plan.summary}</p>
		{/if}
	</div>

	<div class="space-y-2">
		{#each plan.steps as step, i}
			<div
				class="rounded-lg border border-base-300/70 bg-base-200/40 p-2.5 text-xs space-y-1.5"
				data-testid={`copilot-plan-step-${i}`}
			>
				<div class="flex items-start gap-2">
					<input
						type="checkbox"
						class="checkbox checkbox-xs checkbox-primary mt-0.5"
						checked={step.checked}
						disabled={plan.status !== 'awaiting_approval' || !step.authorized}
						onchange={() => copilot.togglePlanStep(turnId, step.id)}
					/>
					<div class="flex-1 min-w-0 space-y-0.5">
						<div class="flex flex-wrap items-center justify-between gap-1">
							<span class="font-semibold leading-snug">{i + 1}. {step.title}</span>
							{#if !step.authorized}
								<span class="badge badge-xs badge-error badge-soft">Requires {step.requiredRoles.join('/')}</span>
							{:else if step.status === 'running'}
								<span class="badge badge-xs badge-info"><span class="loading loading-spinner loading-xs mr-1"></span>Running</span>
							{:else if step.status === 'done'}
								<span class="badge badge-xs badge-success badge-soft">Done</span>
							{:else if step.status === 'failed'}
								<span class="badge badge-xs badge-error badge-soft">Failed</span>
							{:else if step.status === 'skipped'}
								<span class="badge badge-xs badge-ghost">Skipped</span>
							{/if}
						</div>
						<div class="font-mono text-[10px] opacity-65 break-all">
							{step.method} {step.path}
						</div>
						{#if step.resultMessage && step.status !== 'pending'}
							<div class="text-[10px] {step.status === 'failed' ? 'text-error' : 'opacity-70'}">
								{step.resultMessage}
							</div>
						{/if}
						{#if step.body !== undefined}
							<details class="mt-1">
								<summary class="text-[10px] link opacity-70 cursor-pointer">Payload JSON</summary>
								<pre class="mt-1 p-2 rounded bg-base-100 border border-base-300 text-[10px] overflow-x-auto">{JSON.stringify(step.body, null, 2)}</pre>
							</details>
						{/if}
					</div>
				</div>
			</div>
		{/each}
	</div>

	{#if plan.status === 'awaiting_approval'}
		<div class="flex flex-wrap items-center gap-2 pt-1">
			<button
				type="button"
				class="btn btn-primary btn-xs"
				data-testid="copilot-approve-plan-btn"
				disabled={selectedCount === 0}
				onclick={() => copilot.approveAndExecutePlan(turnId)}
			>
				Approve & Execute ({selectedCount} {selectedCount === 1 ? 'step' : 'steps'})
			</button>
			<button
				type="button"
				class="btn btn-outline btn-xs"
				data-testid="copilot-reject-plan-btn"
				onclick={() => copilot.rejectPlan(turnId)}
			>
				Reject / Revise
			</button>
		</div>
	{:else if plan.status === 'executing'}
		<div class="flex items-center gap-2 pt-1">
			<button
				type="button"
				class="btn btn-error btn-outline btn-xs"
				data-testid="copilot-abort-plan-btn"
				onclick={() => copilot.abortPlan()}
			>
				Abort Remaining Steps
			</button>
		</div>
	{/if}
</div>
