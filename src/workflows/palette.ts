/**
 * Búsqueda de la paleta del editor: la misma del agente (`workflow_manage` `search`, que corre
 * `boetos_workflows::search` en el host). Se devuelven las fichas completas del catálogo cargado,
 * en el orden que dio la búsqueda.
 */
import type { ComponentSpec } from '../shared/workflow-ipc/ComponentSpec';
import * as api from './api';
import { baseType } from './graph';
import { wf } from './store.svelte';

export async function search(query: string, category: string | null): Promise<ComponentSpec[]> {
  try {
    const view = await api.manage({ action: 'search', query, category });
    if (view.kind !== 'hits') return [];
    return view.components.map((hit) => wf.catalog.get(baseType(hit.type))).filter((spec): spec is ComponentSpec => !!spec);
  } catch {
    return [];
  }
}
