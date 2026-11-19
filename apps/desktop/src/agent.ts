// Agent features: what Commonshell agent sessions do, picked at run time
// (desktop only). Mirrors cs_memory::features and the agent_* commands in
// apps/desktop/src-tauri/src/memory.rs; keep in sync.

import { sessionsAvailable } from "./sessions";

export const agentAvailable = sessionsAvailable;

export interface AgentFeature {
  name: string;
  /** The .env key, e.g. CS_AGENT_RECALL. */
  key: string;
  description: string;
  on: boolean;
}

export interface AgentFeatures {
  features: AgentFeature[];
  /** Keys set in the app's environment, which win over the saved setting. */
  overridden: string[];
}

async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const agent = {
  features: () => invoke<AgentFeatures>("agent_features"),
  setFeature: (name: string, on: boolean) => invoke<AgentFeatures>("agent_set_feature", { name, on }),
};
