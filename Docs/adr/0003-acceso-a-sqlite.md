# ADR-0003: Acceso a SQLite y modelo de escritura

**Estado:** Aceptada (2026-12-18) · **Se decide en:** fase 1 · **Requisitos:** TASK-02, DATA-01, ARCH-01, PERF-01

**Evidencia al aceptar:** `crates/boetos-tasks/src/sqlite.rs` implementa el actor escritor único por canal `mpsc`, `journal_mode=WAL`, `busy_timeout` de 2 s y `foreign_keys=ON`; la suite de contrato compartida memoria/SQLite, las migraciones y la atomicidad pasan en `cargo test --workspace --locked`, y el flujo vertical completo se verificó con la app real (ver `../registros/2026-12-18-fase-1-windows.md`).

## Contexto

El servicio de tareas exige transiciones atómicas (estado + evento + resultado), resolución de carreras entre resultado y cancelación, cursores de snapshot consistentes y bajo consumo. Las pruebas deben ejecutarse con memoria o con SQLite temporal.

## Opciones

| Opción | A favor | En contra |
|---|---|---|
| **rusqlite + hilo escritor dedicado** | Síncrono y predecible; un único escritor serializa transacciones y elimina `SQLITE_BUSY` entre escritores; lecturas en conexiones aparte. | Requiere un canal entre el runtime async y el hilo escritor. |
| **sqlx (async)** | API async nativa; consultas comprobadas en compilación. | Pool con varios escritores posibles; más dependencias; la comprobación en compilación necesita base de datos en build. |

## Decisión propuesta

`rusqlite` con un actor escritor único que recibe comandos de dominio (por ejemplo, `Transition { attempt_id, expected_state, target, event, result }`) y ejecuta cada uno en una transacción `IMMEDIATE`. Lecturas en un pequeño conjunto de conexiones de solo lectura. Configuración: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout` acotado y statements cacheados. Migraciones versionadas embebidas y probadas por separado.

## Consecuencias

- Las transiciones condicionadas (`UPDATE … WHERE state = ?`) dentro del escritor único resuelven la carrera de forma determinista.
- El adaptador en memoria implementa el mismo contrato y pasa la misma suite compartida.
- Si en el futuro se necesitan escrituras concurrentes de alto volumen (por ejemplo, telemetría de subagentes), evaluarlo en un ADR nuevo.
