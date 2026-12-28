/** Textos de la app, en el idioma del teléfono. */
const es = {
  unlock: 'Desbloquear',
  locked: 'Boetos está bloqueado.',
  lead: 'Vinculá este teléfono con tu computadora. En Boetos, abrí Ajustes > Celulares, activá el acceso y tocá «Vincular un celular».',
  scan: 'Leer el código QR',
  cancel: 'Cancelar',
  compare: 'Confirmá en la computadora solo si muestra este mismo número.',
  waiting: 'Esperando la confirmación…',
  chats: 'Chats',
  newChat: 'Chat nuevo',
  refresh: 'Actualizar',
  noChats: 'Todavía no hay chats.',
  back: 'Volver',
  readOnly: 'Este chat está en «Automático»: desde el teléfono solo se puede leer.',
  earlier: 'Hay mensajes anteriores: miralos en la computadora.',
  placeholder: 'Escribí un mensaje',
  send: 'Enviar',
  stop: 'Detener',
  forget: 'Desvincular',
  forgetAsk: '¿Desvincular este teléfono? Para volver a usarlo hay que leer otro QR.',
  other: 'Otra respuesta',
  answer: 'Responder',
  answered: 'Respondida.',
  dismissed: 'Sin responder.',
  answerOnComputer: 'Se contesta en la computadora.',
  decideOnComputer: 'Se aprueba o rechaza en la computadora.',
  'error.unreachable': 'No se pudo conectar. La computadora tiene que estar encendida, con Boetos abierto, el acceso activado y este teléfono vinculado.',
  'error.auth': 'No se confirmó tu identidad.',
  'error.no_screen_lock': 'Configurá un bloqueo de pantalla (PIN o huella) en el teléfono para usar Boetos.',
  'error.bad_qr': 'Ese código no es una vinculación de Boetos.',
  'error.pairing_rejected': 'La computadora rechazó la vinculación o el código venció. Generá otro.',
  'error.camera': 'Sin permiso para usar la cámara. Habilitalo en los ajustes del teléfono.',
  'error.busy': 'Boetos todavía está contestando en ese chat.',
  'error.approval_automatic': 'Ese chat está en «Automático» y no admite mensajes desde el teléfono.',
  'error.other': 'La computadora no pudo completar el pedido ({code}).',
};

const en: typeof es = {
  unlock: 'Unlock',
  locked: 'Boetos is locked.',
  lead: 'Pair this phone with your computer. In Boetos, open Settings > Phones, turn access on and press “Pair a phone”.',
  scan: 'Scan the QR code',
  cancel: 'Cancel',
  compare: 'Confirm on the computer only if it shows this same number.',
  waiting: 'Waiting for confirmation…',
  chats: 'Chats',
  newChat: 'New chat',
  refresh: 'Refresh',
  noChats: 'No chats yet.',
  back: 'Back',
  readOnly: 'This chat is set to “Automatic”: from the phone you can only read it.',
  earlier: 'There are earlier messages: see them on the computer.',
  placeholder: 'Write a message',
  send: 'Send',
  stop: 'Stop',
  forget: 'Unpair',
  forgetAsk: 'Unpair this phone? You will need to scan another QR to use it again.',
  other: 'Another answer',
  answer: 'Answer',
  answered: 'Answered.',
  dismissed: 'Not answered.',
  answerOnComputer: 'Answer it on the computer.',
  decideOnComputer: 'Approve or reject it on the computer.',
  'error.unreachable': 'Could not connect. The computer must be on, with Boetos open, access turned on and this phone paired.',
  'error.auth': 'Your identity was not confirmed.',
  'error.no_screen_lock': 'Set a screen lock (PIN or fingerprint) on the phone to use Boetos.',
  'error.bad_qr': 'That code is not a Boetos pairing.',
  'error.pairing_rejected': 'The computer rejected the pairing or the code expired. Create another one.',
  'error.camera': 'No permission to use the camera. Allow it in the phone settings.',
  'error.busy': 'Boetos is still replying in that chat.',
  'error.approval_automatic': 'That chat is set to “Automatic” and takes no messages from the phone.',
  'error.other': 'The computer could not complete the request ({code}).',
};

export const language = navigator.language.startsWith('es') ? 'es' : 'en';
const texts = language === 'es' ? es : en;

export function t(key: keyof typeof es): string {
  return texts[key];
}

/** El mensaje para un código de error de la app o de la PC. */
export function errorText(code: unknown): string {
  const key = `error.${String(code)}` as keyof typeof es;
  return texts[key] ?? texts['error.other'].replace('{code}', String(code));
}
