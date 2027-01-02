/**
 * Lugares y recordatorios por lugar (ADR-0037). Viven solo en el teléfono: la PC no recibe ni los
 * nombres ni las coordenadas, y el agente no puede consultarlos. `PlacePlugin.kt` guarda este
 * estado, registra las geocercas de Android y marca lo ya avisado, aun con la app cerrada.
 */

/** Metros. Con menos, la detección en segundo plano falla más de lo que acierta. */
export const MIN_RADIUS = 150;
export const MAX_RADIUS = 5000;
/** Android admite pocas geocercas por app. */
export const MAX_PENDING = 50;

export interface Place { id: number; name: string; lat: number; lon: number; radius: number }
export interface PlaceReminder { id: number; place: number; text: string; on: 'arrive' | 'leave'; fired: boolean }
export interface Places { places: Place[]; reminders: PlaceReminder[] }

export const noPlaces: Places = { places: [], reminders: [] };

const nextId = (items: { id: number }[]) => items.reduce((max, item) => Math.max(max, item.id), 0) + 1;

const radius = (meters: number) => Math.round(Math.min(MAX_RADIUS, Math.max(MIN_RADIUS, Number(meters) || MIN_RADIUS)));

/** Suma un lugar en `at` o, con `id`, le cambia el nombre y el radio. Sin nombre no cambia nada. */
export function savePlace(state: Places, place: { id?: number; name: string; radius: number; at?: { lat: number; lon: number } }): Places {
  const name = place.name.trim().slice(0, 60);
  if (!name) return state;
  if (place.id !== undefined) {
    return { ...state, places: state.places.map((item) => (item.id === place.id ? { ...item, name, radius: radius(place.radius) } : item)) };
  }
  if (!place.at) return state;
  return { ...state, places: [...state.places, { id: nextId(state.places), name, radius: radius(place.radius), lat: place.at.lat, lon: place.at.lon }] };
}

/** Borra el lugar y sus recordatorios: no queda ninguna geocerca suya. */
export function removePlace(state: Places, id: number): Places {
  return { places: state.places.filter((place) => place.id !== id), reminders: state.reminders.filter((item) => item.place !== id) };
}

/** Agrega un recordatorio; no cambia nada sin texto, sin el lugar o con `MAX_PENDING` sin avisar. */
export function addPlaceReminder(state: Places, place: number, text: string, on: 'arrive' | 'leave'): Places {
  const clean = text.trim().slice(0, 300);
  if (!clean || !state.places.some((item) => item.id === place)) return state;
  if (state.reminders.filter((item) => !item.fired).length >= MAX_PENDING) return state;
  return { ...state, reminders: [...state.reminders, { id: nextId(state.reminders), place, text: clean, on, fired: false }] };
}

export function removePlaceReminder(state: Places, id: number): Places {
  return { ...state, reminders: state.reminders.filter((item) => item.id !== id) };
}
