---
name: Reporte de error
about: Algo no funciona como debería (para personas que usan o prueban Boetos)
title: "[Bug] "
labels: ["bug", "triage"]
assignees: []
---

> Antes de enviar: buscá si ya existe un issue igual (abiertos y cerrados) y leé [CONTRIBUTING.md](../blob/develop/CONTRIBUTING.md). Un issue = un problema. Sin entorno ni pasos para reproducir no se puede investigar y se cierra pidiendo los datos.
> **Nunca pegues claves, tokens ni contenido de personas** (mensajes, archivos, repositorios privados). Tachá o reemplazá lo sensible, también en capturas y logs.

## Resumen

<!-- Una o dos frases: qué falla y qué impacto tiene (no abre, pierde datos, se ve mal, es molesto...). -->

## Pasos para reproducir

<!-- Numerados y exactos, desde la app recién abierta. Cuanto más mínimos, mejor. -->

1. 
2. 
3. 

## Resultado esperado

<!-- Qué debería pasar. -->

## Resultado obtenido

<!-- Qué pasa en realidad. Copiá el texto exacto de los errores. -->

## Frecuencia

- [ ] Siempre
- [ ] A veces (¿cuándo? ¿1 de cada cuántas veces?)
- [ ] Una sola vez
- [ ] Empezó después de un cambio (actualización, driver, otra app...): ¿cuál?

## Evidencia

<!--
Adjuntá lo que muestre el problema (arrastrá los archivos acá):
- Captura de pantalla de la ventana afectada (no del escritorio completo) o grabación corta (menos de 30 s) del problema.
- Log: <datos>\logs\boetos.log (ver CONTRIBUTING.md). Para más detalle, arrancá con BOETOS_LOG=debug y reproducilo de nuevo. Recortá las líneas alrededor del error.
- Si es un cierre inesperado: hora aproximada y la última acción hecha.
Si no podés adjuntar algo, decí por qué.
-->

## Entorno

<!-- Completá todo lo que puedas; son los datos para saber si pasa en otros equipos. -->

**Boetos**
- Versión o commit SHA (instalador MSI, compilación propia, rama):
- Origen: instalador / compilación local (`npm run dev`, release)
- Proveedor de IA usado (ninguno / local con Ollama / remoto: cuál) y modelo:
- Voz local activada: sí / no

**Sistema operativo**
- SO y versión/build exacta (p. ej. Windows 11 24H2 build 26100, macOS 15.2):
- Arquitectura: x64 / ARM64
- Idioma del sistema y región:

**Hardware**
- CPU:
- RAM:
- GPU y versión del driver:
- Pantallas: cantidad, resolución, escala (%), frecuencia (Hz), cuál es la principal:

**Software relacionado**
- Navegador/WebView2 (versión de Microsoft Edge WebView2 en Windows):
- Antivirus, VPN, gestores de ventanas o utilidades que intercepten atajos o ventanas:
- Otras instancias de Boetos abiertas: sí / no

## Qué probaste

<!-- Reiniciar la app, datos aislados con BOETOS_DATA_DIR, otra pantalla, otro proveedor... y qué cambió. -->

## Contexto adicional

<!-- Cualquier otra cosa útil. Si sospechás la causa, decilo, pero separado de los hechos. -->
