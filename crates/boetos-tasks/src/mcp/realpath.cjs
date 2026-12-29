// Se precarga en los servidores de Node que corren aislados (sandbox.rs).
// El realpath de Node consulta cada carpeta de la ruta, y dentro del contenedor las de arriba
// (C:\, C:\Users) no se pueden leer: falla hasta para rutas propias. La variante nativa le pide la
// ruta final a Windows y solo necesita acceso al destino, así que no abre nada nuevo.
// Algunos Windows (Server 2025) también se la niegan al contenedor: ahí se resuelve tramo por tramo.
const fs = require('fs');
const { join, parse, resolve, sep } = require('path');

const sync = fs.realpathSync.native;
const callback = fs.realpath.native;
const denied = (error) => error.code === 'EPERM' || error.code === 'EACCES';

/**
 * Ruta real de `path` cuando la variante nativa falló con `error`. Sigue los enlaces que puede leer
 * y toma como está una carpeta de arriba que no puede. Si lo cerrado es el destino, lanza `error`.
 */
function walk(path, error) {
  const split = (full) => [parse(full).root, full.slice(parse(full).root.length).split(sep).filter(Boolean)];
  let [current, parts] = split(resolve(String(path)));
  let links = 0;
  while (parts.length) {
    const next = join(current, parts.shift());
    let link = false;
    try {
      link = fs.lstatSync(next).isSymbolicLink();
    } catch (failure) {
      if (!denied(failure)) throw failure;
      if (!parts.length) throw error;
    }
    if (!link) {
      current = next;
      continue;
    }
    if (++links > 40) throw error;
    const [root, target] = split(resolve(current, fs.readlinkSync(next)));
    current = root;
    parts = [...target, ...parts];
  }
  return current;
}

function realpathSync(path, options) {
  try {
    return sync(path, options);
  } catch (error) {
    if (!denied(error)) throw error;
    return walk(path, error);
  }
}

function realpath(path, options, done) {
  const finish = typeof options === 'function' ? options : done;
  callback(path, typeof options === 'function' ? {} : (options ?? {}), (error, found) => {
    if (!error || !denied(error)) return finish(error, found);
    let real;
    try {
      real = walk(path, error);
    } catch (failure) {
      return finish(failure);
    }
    finish(null, real);
  });
}

fs.realpathSync = Object.assign(realpathSync, { native: realpathSync });
fs.realpath = Object.assign(realpath, { native: realpath });
fs.promises.realpath = (path, options) =>
  new Promise((done, reject) => {
    realpath(path, options, (error, found) => (error ? reject(error) : done(found)));
  });
// Para quien los importa con `import { realpathSync } from 'fs'`.
require('module').syncBuiltinESMExports();
