/** Acceso al host desde la ventana de workflows (TK #57). */
import { invoke } from '@tauri-apps/api/core';
import type {
  WorkflowAction,
  WorkflowRunInput,
  WorkflowRunsView,
  WorkflowSchedulerInput,
  WorkflowSchedulerView,
  WorkflowStarted,
  WorkflowView,
} from '../shared/ipc.generated';

/** Operaciones sobre definiciones. Un error llega como texto del host (`not_found`, `forbidden`…). */
export const manage = (request: WorkflowAction) => invoke<WorkflowView>('workflow_manage', { request });
export const run = (request: WorkflowRunInput) => invoke<WorkflowStarted>('workflow_run', { request });
export const runs = (workflowId: string, runId?: string) =>
  invoke<WorkflowRunsView>('workflow_runs', { workflowId, runId: runId ?? null });
export const cancel = (runId: string) => invoke<boolean>('workflow_cancel', { runId });
export const scheduler = () => invoke<WorkflowSchedulerView>('workflow_scheduler');
export const setScheduler = (request: WorkflowSchedulerInput) =>
  invoke<WorkflowSchedulerView>('workflow_scheduler_set', { request });
