// Permite importar en `node --test` los módulos con runas (`*.svelte.ts`) tal como los usa la app:
// resuelve las rutas sin extensión y compila las runas con el compilador de Svelte.
import { existsSync, readFileSync } from 'node:fs';
import { registerHooks, stripTypeScriptTypes } from 'node:module';
import { fileURLToPath } from 'node:url';
import { compileModule } from 'svelte/compiler';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && context.parentURL?.startsWith('file:')) {
      const url = new URL(specifier, context.parentURL).href;
      if (!existsSync(fileURLToPath(url)) && existsSync(fileURLToPath(`${url}.ts`))) return next(`${url}.ts`, context);
    }
    return next(specifier, context);
  },
  load(url, context, next) {
    if (!url.endsWith('.svelte.ts')) return next(url, context);
    const filename = fileURLToPath(url);
    const source = stripTypeScriptTypes(readFileSync(filename, 'utf8'));
    const { code, map } = compileModule(source, { filename, generate: 'client' }).js;
    // Con el mapa, la cobertura (--enable-source-maps) cae en las líneas del archivo y no en las del compilado.
    map.sources = [url];
    const inline = Buffer.from(JSON.stringify(map)).toString('base64');
    return { format: 'module', shortCircuit: true, source: code + '\n//# sourceMappingURL=data:application/json;base64,' + inline };
  },
});
