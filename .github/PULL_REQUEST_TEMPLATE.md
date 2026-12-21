## Qué cambia y por qué

<!-- Resumen breve. Un PR = un cambio. -->

## Issue

<!-- Todo PR referencia un issue aprobado: "Closes #N" o "Refs #N". -->

## Cómo se probó

<!-- Comandos exactos que corriste y su resultado. -->

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `cargo test --workspace --locked`
- [ ] `npm run check` / `npm run build`
- [ ] Contrato IPC regenerado si lo toqué (`export_ipc --check`, `export-types --check`)
- [ ] Prueba manual por plataforma, con evidencia (si toca UI, foco o gestos)

## Entorno de las pruebas manuales

<!-- SO y build, hardware relevante, pantallas y escala. "N/A" si no hubo pruebas manuales. -->

## Documentación

- [ ] Actualicé los docs que el cambio invalida (y GLOSSARY.md / ADR si corresponde)
- [ ] No incluí secretos, claves ni contenido de personas

> La rama destino por defecto es `develop`. Quien mantiene el repo decide si el PR se integra ahí o se redirige a otra rama.
