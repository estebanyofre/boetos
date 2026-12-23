"""Permisos reales para los simulacros del IPC.

El simulacro contesta en lugar del host, así que sin esto una llamada sin permiso pasaría la
prueba y fallaría en la app. `mock_host` rechaza lo que la capability de la ventana no concede,
igual que Tauri, y también lo que el simulacro no sabe contestar (devuelve `UNKNOWN`).
"""
import json
from pathlib import Path

UNKNOWN = "__sin_simular__"
CAPABILITIES = Path(__file__).resolve().parents[2] / "src-tauri" / "capabilities"


# Todo rechazo de cualquier página; la prueba termina exigiendo que esté vacío.
rejected: list[str] = []


def allowed(window: str) -> list[str]:
    """Comandos que la capability de esa ventana concede, como los recibe `invoke`."""
    names = []
    for name in json.loads((CAPABILITIES / f"{window}.json").read_text("utf-8"))["permissions"]:
        if name.startswith("allow-"):
            names.append(name.removeprefix("allow-").replace("-", "_"))
        else:  # core:window:allow-set-size -> plugin:window|set_size
            _, plugin, command = name.split(":")
            names.append(f"plugin:{plugin}|{command.removeprefix('allow-').replace('-', '_')}")
    return names


def mock_host(context, mock: str, window: str) -> None:
    """Instala en el contexto el simulacro de `window` (`avatar`, `panel` o `workflows`) con sus permisos."""
    context.expose_function("rejectedIpc", lambda command: rejected.append(f"{window}: {command}"))
    context.add_init_script(mock + """
(() => {
  const allowed = new Set(%s);
  const internals = window.__TAURI_INTERNALS__;
  const answer = internals.invoke.bind(internals);
  const reject = (command, reason) => {
    window.rejectedIpc(`${command} ${reason}`);
    throw `${command} ${reason}`;
  };
  internals.invoke = async (command, args, options) => {
    if (!allowed.has(command)) reject(command, 'sin permiso');
    const reply = await answer(command, args, options);
    return reply === %s ? reject(command, 'sin simular') : reply;
  };
})();
""" % (json.dumps(allowed(window)), json.dumps(UNKNOWN)))
