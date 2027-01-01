export type AiProviderId =
	| 'webllm'
	| 'openrouter'
	| 'ollama'
	| 'gemini'
	| 'anthropic'
	| 'openai';

export type RiskLevel = 'low' | 'medium' | 'high';

export interface ChatMessage {
	role: 'system' | 'user' | 'assistant';
	content: string;
}

export interface ProviderConfig {
	provider: AiProviderId;
	model: string;
	apiKey: string;
	baseUrl: string;
	webllmCdnUrl: string;
	temperature: number;
	rememberKeys: boolean;
}

export interface StreamCallbacks {
	onToken: (delta: string) => void;
	onThinking?: (delta: string) => void;
	onProgress?: (text: string, progress?: number) => void;
	signal?: AbortSignal;
}

export interface ToolTraceEntry {
	tool: string;
	args: Record<string, unknown>;
	summary: string;
	ok: boolean;
}

export type StepStatus = 'pending' | 'running' | 'done' | 'failed' | 'skipped';

export interface ActionPlanStep {
	id: string;
	tool: string;
	title: string;
	method: 'POST' | 'PUT' | 'DELETE';
	path: string;
	body?: unknown;
	args: Record<string, unknown>;
	requiredRoles: string[];
	risk: RiskLevel;
	checked: boolean;
	authorized: boolean;
	status: StepStatus;
	resultMessage?: string;
}

export type PlanStatus = 'awaiting_approval' | 'executing' | 'completed' | 'rejected' | 'aborted';

export interface ActionPlan {
	id: string;
	title: string;
	summary: string;
	risk: RiskLevel;
	status: PlanStatus;
	steps: ActionPlanStep[];
}

export interface CopilotTurn {
	id: string;
	role: 'user' | 'assistant';
	content: string;
	timestamp: string;
	toolTrace?: ToolTraceEntry[];
	plan?: ActionPlan;
	streaming?: boolean;
	error?: string;
}

export interface CopilotRouteContext {
	path: string;
	clusterId: number | null;
	clusterSection: string | null;
	orgSection: string | null;
	label: string;
}
