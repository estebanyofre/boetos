import { invoke } from '@tauri-apps/api/core';
import type {
  AppSettings, AppSettingsView, CredentialIpcError, CredentialStatus, ReviewIpcError, ReviewPlanView,
} from '../shared/ipc.generated';

/** Frontera de ajustes, credenciales y preparación de revisiones. La demo vive en task-demo.ts. */
export interface ReviewApi {
  getSettings(): Promise<AppSettingsView>;
  setSettings(settings: AppSettings): Promise<AppSettingsView>;
  prepareReview(patch: string, objective?: string): Promise<ReviewPlanView>;
  discardPlan(planId: string): Promise<void>;
  credentialStatus(reference: string): Promise<CredentialStatus>;
  saveCredential(reference: string, secret: string): Promise<void>;
  deleteCredential(reference: string): Promise<void>;
}

export type IpcErrorCode = ReviewIpcError | CredentialIpcError;

export const nativeReviewApi: ReviewApi = {
  getSettings: () => invoke('get_settings'),
  setSettings: (settings) => invoke('set_settings', { settings }),
  prepareReview: (patch, objective) => invoke('prepare_review', { patch, objective: objective ?? null }),
  discardPlan: (planId) => invoke('discard_review_plan', { planId }),
  credentialStatus: (reference) => invoke('credential_status', { reference }),
  saveCredential: (reference, secret) => invoke('save_credential', { reference, secret }),
  deleteCredential: (reference) => invoke('delete_credential', { reference }),
};
