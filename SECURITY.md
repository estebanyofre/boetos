# Política de seguridad

*English version [below](#security-policy).*

## Versiones con soporte

Solo recibe correcciones de seguridad la [última versión publicada](https://github.com/estebanyofre/boetos/releases/latest). Antes de reportar, comprobá que el problema siga ahí.

## Reportar una vulnerabilidad

**No abras un issue, un PR ni una discusión pública.** Usá el [aviso privado de GitHub](https://github.com/estebanyofre/boetos/security/advisories/new): solo lo ven quien reporta y el mantenedor. Podés escribir en español o en inglés.

Incluí:

- versión de Boetos o commit, y sistema operativo;
- qué puede lograr un atacante y qué necesita para lograrlo;
- pasos mínimos para reproducirlo, con datos de prueba;
- si ya es público o lo reportaste en otro lado.

No incluyas claves, tokens ni datos de personas. Si una clave tuya quedó expuesta, rotala primero.

## Qué esperar

El proyecto lo mantiene una sola persona, así que no hay un plazo de respuesta garantizado. El seguimiento, la corrección y la fecha de publicación se acuerdan en el mismo aviso. No hay programa de recompensas.

## Alcance

Interesa todo lo que rompa una garantía de [Seguridad y privacidad](Docs/SECURITY_MODEL.md). Por ejemplo:

- leer o enviar a otro destino una clave guardada;
- ejecutar una acción sin la aprobación que exige su nivel;
- salir del aislamiento de un servidor MCP local;
- acceder desde un teléfono sin vincular;
- alterar los instaladores o el proceso de publicación.

No es una vulnerabilidad lo que ese documento describe como límite conocido, como lo que puede hacer un servidor MCP en modo de confianza. Los fallos de una dependencia se reportan a su proyecto, salvo que Boetos los vuelva explotables.

---

# Security policy

## Supported versions

Only the [latest release](https://github.com/estebanyofre/boetos/releases/latest) gets security fixes. Please check that the problem still happens there.

## Reporting a vulnerability

**Do not open a public issue, pull request or discussion.** Use a [private GitHub advisory](https://github.com/estebanyofre/boetos/security/advisories/new): only you and the maintainer can see it. Spanish and English are both fine.

Include:

- the Boetos version or commit, and your operating system;
- what an attacker can achieve and what they need to do it;
- minimal steps to reproduce it, using test data;
- whether it is already public or reported elsewhere.

Leave out keys, tokens and personal data. If one of your keys was exposed, rotate it first.

## What to expect

One person maintains this project, so there is no guaranteed response time. Follow-up, the fix and the disclosure date are agreed in the advisory. There is no bounty program.

## Scope

Anything that breaks a guarantee in the [security model](Docs/SECURITY_MODEL.md) (in Spanish) is in scope, such as reading a stored key, skipping a required approval, escaping the local MCP server sandbox, getting in from an unpaired phone, or tampering with the installers. Limits that document already describes are not vulnerabilities. Report dependency bugs to their own project, unless Boetos makes them exploitable.
