import { Channel, invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { ActivityEvent } from '../shared/task-ipc/ActivityEvent';
import type { ActivitySnapshot } from '../shared/task-ipc/ActivitySnapshot';
import type { AttemptState } from '../shared/task-ipc/AttemptState';
import type { StartedTask } from '../shared/task-ipc/StartedTask';
import type { StartTaskInput } from '../shared/task-ipc/StartTaskInput';
import type { StreamChunk } from '../shared/task-ipc/StreamChunk';
import type { Task } from '../shared/task-ipc/Task';
import type { TaskHistoryCursor } from '../shared/task-ipc/TaskHistoryCursor';

import { TASK_SCHEMA_VERSION, type TaskIpcError } from '../shared/ipc.generated';

export { TASK_SCHEMA_VERSION, type TaskIpcError };

/** Frontera del flujo de tareas: la implementación nativa llama a Tauri; la demo vive en task-demo.ts. */
export interface TaskApi {
  startTask(requestId: string, input: StartTaskInput): Promise<StartedTask>;
  retryTask(taskId: string, input: StartTaskInput): Promise<StartedTask>;
  cancelTask(taskId: string): Promise<AttemptState>;
  getTask(taskId: string): Promise<Task | null>;
  /** Initial live projection, or an older page strictly before the given key. */
  getActivity(before?: TaskHistoryCursor): Promise<ActivitySnapshot>;
  /** Resuelve cuando los oyentes ya están registrados. */
  watchActivity(onEvent: (event: ActivityEvent) => void, onResync: () => void): Promise<() => void>;
  watchStream(onChunk: (chunk: StreamChunk) => void): Promise<() => void>;
}

export function errorCode(error: unknown): string | undefined {
  return typeof error === 'string' ? error : undefined;
}

const target = { target: { kind: 'WebviewWindow', label: 'panel' } } as const;

export const nativeTaskApi: TaskApi = {
  startTask: (requestId, input) => invoke('start_task', { requestId, input }),
  retryTask: (taskId, input) => invoke('retry_task', { taskId, input }),
  cancelTask: (taskId) => invoke('cancel_task', { taskId }),
  getTask: (taskId) => invoke('get_task', { taskId }),
  getActivity: (before) => invoke('get_activity', before ? { before } : undefined),
  async watchActivity(onEvent, onResync) {
    const stops: UnlistenFn[] = [];
    stops.push(await listen<ActivityEvent>('task_activity', ({ payload }) => onEvent(payload), target));
    stops.push(await listen<null>('task_activity_resync', () => onResync(), target));
    return () => stops.forEach((stop) => stop());
  },
  async watchStream(onChunk) {
    const stream = new Channel<StreamChunk>(onChunk);
    const subscriptionId = await invoke<number>('subscribe_stream', { stream });
    return () => { void invoke('unsubscribe_stream', { subscriptionId }).catch(console.error); };
  },
};
