// Se precarga en los servidores de Node que corren aislados (sandbox.rs).
// El realpath de Node consulta cada carpeta de la ruta, y dentro del contenedor las de arriba
// (C:\, C:\Users) no se pueden leer: falla hasta para rutas propias. La variante nativa le pide la
// ruta final a Windows y solo necesita acceso al destino, así que no abre nada nuevo.
const fs = require('fs');

const sync = fs.realpathSync.native;
const callback = fs.realpath.native;

fs.realpathSync = Object.assign((path, options) => sync(path, options), { native: sync });
fs.realpath = Object.assign((path, options, done) => callback(path, options, done), { native: callback });
fs.promises.realpath = (path, options) =>
  new Promise((resolve, reject) => {
    callback(path, options ?? {}, (error, found) => (error ? reject(error) : resolve(found)));
  });
// Para quien los importa con `import { realpathSync } from 'fs'`.
require('module').syncBuiltinESMExports();
