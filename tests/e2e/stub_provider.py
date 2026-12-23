"""Proveedor de mentira para la prueba nativa de punta a punta (sin red real ni claves).

Servidor HTTP en `127.0.0.1` que implementa `POST /v1/chat/completions` con
streaming SSE, igual que un endpoint OpenAI-compatible. Responde una revisión
JSON válida según el contrato `diff_summary@1.1.0` (ver
`crates/boetos-review/src/review-schema.json`; el archivo
`crates/boetos-provider/prompts/diff_summary@1.1.0.schema.json` no existe: el
esquema que incluye el adaptador es `REVIEW_SCHEMA` de `boetos-review`).

El pedido trae el mensaje del usuario con un bloque `<review_data>` cuyo JSON
llega con `<` y `>` escapados (`\\u003c`/`\\u003e`); `json.loads` los decodifica
solo. De `prepared_diff` se toman los ids de hunks realmente presentes (p. ej.
`F1:H1`) y la respuesta cita sólo algunos de esos ids, para que el validador
acepte la respuesta.

Modos:
- `ok`: una respuesta válida.
- `repair`: la primera respuesta cita un id inexistente (dispara la reparación
  del host); la segunda, que llega cuando el pedido trae `repair`, es válida.
- `refuse`: HTTP 401 con un cuerpo de error de OpenAI (`invalid_api_key`).
- `slow`: demora los fragmentos (~1 s entre fragmentos) para dar tiempo a cancelar.
- `chat`: contesta con `replies`, en orden, y repite la última; como un proveedor rápido.

Registra cada pedido (cantidad, si traía `response_format`, si traía `repair`).
Nunca registra ni expone la cabecera `Authorization`.

Uso:
- Como módulo: `StubProvider()` con `start()`/`stop()`; `mode` se cambia en caliente.
- Independiente: `python -I tests/e2e/stub_provider.py --selftest` verifica el
  formato de pedido y de respuesta SSE contra un pedido idéntico al que arma el host.
"""
from __future__ import annotations

import json
import re
import sys
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.request import urlopen

HOST = "127.0.0.1"
ROUTE = "/v1/chat/completions"

# Texto distintivo del resumen, para que la prueba lo busque en el panel.
SUMMARY_OK = "Resumen de mentira: el cambio agrega un segundo canal de aviso."
SUMMARY_REPAIRED = "Resumen reparado de mentira: el cambio agrega un segundo canal de aviso."
SUMMARY_BROKEN = "Resumen roto de mentira: cita una referencia que no existe."


def build_review(prepared_diff: str, language: str, *, broken: bool, repaired: bool) -> dict:
    """Revisión JSON válida (o con una referencia inexistente, para reparar).

    `broken` cita `F9:H9`, que no está en el manifiesto, y dispara el camino de
    reparación del coordinador (primera respuesta del modo `repair`). La respuesta
    reparada (`repaired`, cuando el pedido trae `repair`) cita sólo ids reales.
    """
    ids = list(dict.fromkeys(re.findall(r"\bF\d+:H\d+\b", prepared_diff)))
    cited = ids[:2] or ["F1:H1"]
    good_refs = ["F9:H9"] if broken else cited
    if broken:
        summary = SUMMARY_BROKEN
    elif repaired:
        summary = SUMMARY_REPAIRED
    else:
        summary = SUMMARY_OK
    return {
        "language": language or "es",
        "summary": summary,
        "changes": [
            {
                "title": "Segundo canal de aviso",
                "detail": "Después de enviar el correo, la función llama a send_inbox con el id del usuario y el mismo texto.",
                "refs": cited,
            }
        ],
        "risks": [
            {
                "detail": "Si send_inbox falla, la función puede terminar sin devolver True aunque el correo ya haya salido.",
                "refs": good_refs,
            }
        ],
    }


def extract_review_data(payload: dict) -> dict:
    """Extrae el JSON del bloque `<review_data>` del mensaje del usuario."""
    for message in reversed(payload.get("messages") or []):
        if message.get("role") != "user":
            continue
        content = message.get("content") or ""
        match = re.search(r"<review_data>\n(.*?)\n</review_data>", content, re.DOTALL)
        if match:
            return json.loads(match.group(1))
    return {}


def sse_event(data: str) -> str:
    return f"data: {data}\n\n"


def chat_chunk(content: str | None, finish_reason: str | None, usage: dict | None = None) -> str:
    chunk: dict = {
        "id": "chatcmpl-stub",
        "object": "chat.completion.chunk",
        "choices": [
            {"index": 0, "delta": ({"content": content} if content is not None else {}), "finish_reason": finish_reason}
        ],
    }
    if usage is not None:
        chunk["usage"] = usage
        chunk["choices"] = []
    return json.dumps(chunk, ensure_ascii=False)


class StubProvider:
    """Servidor SSE de mentira + registro de pedidos. Modo cambiable en caliente."""

    def __init__(self) -> None:
        self._mode = "ok"
        self._lock = threading.Lock()
        self.requests: list[dict] = []
        self.replies: list[str] = ["ok"]
        self.server: ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None

    # --- ciclo de vida -----------------------------------------------------------------
    def start(self) -> None:
        if self.server is not None:
            return
        # Puerto 0: el sistema elige uno libre y `server_port` lo informa, sin carrera.
        self.server = ThreadingHTTPServer((HOST, 0), StubHandler)
        self.server.stub = self  # type: ignore[attr-defined]
        self._thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self._thread.start()

    def stop(self) -> None:
        if self.server is None:
            return
        self.server.shutdown()
        self.server.server_close()
        self.server = None
        self._thread = None

    def wait_ready(self, timeout: float = 10.0) -> bool:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                with urlopen(f"{self.base}/healthz", timeout=1.0) as response:
                    if response.status == 200:
                        return True
            except OSError:
                time.sleep(0.1)
        return False

    @property
    def base(self) -> str:
        if self.server is None:
            raise RuntimeError("el servidor no está iniciado")
        return f"http://{HOST}:{self.server.server_port}"

    @property
    def endpoint(self) -> str:
        return f"{self.base}{ROUTE}"

    @property
    def port(self) -> int:
        if self.server is None:
            raise RuntimeError("el servidor no está iniciado")
        return int(self.server.server_port)

    # --- modo y registro ----------------------------------------------------------------
    @property
    def mode(self) -> str:
        with self._lock:
            return self._mode

    @mode.setter
    def mode(self, value: str) -> None:
        if value not in {"ok", "repair", "refuse", "slow", "chat"}:
            raise ValueError(f"modo desconocido: {value}")
        with self._lock:
            self._mode = value

    def next_reply(self) -> str:
        with self._lock:
            return self.replies.pop(0) if len(self.replies) > 1 else self.replies[0]

    def count(self) -> int:
        return len(self.requests)

    def log_request(self, payload: dict) -> dict:
        """Registra el pedido. Nunca mira las cabeceras: no hay Authorization acá."""
        review_data = extract_review_data(payload)
        entry = {
            "n": len(self.requests) + 1,
            "mode": self.mode,
            "model": payload.get("model"),
            "stream": payload.get("stream"),
            "has_response_format": "response_format" in payload,
            "has_repair": "repair" in review_data,
            "has_prepared_diff": "prepared_diff" in review_data,
            "language": review_data.get("language"),
        }
        with self._lock:
            self.requests.append(entry)
        return entry


class StubHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    @property
    def stub(self) -> StubProvider:
        return self.server.stub  # type: ignore[attr-defined]

    def log_message(self, *args: object) -> None:  # silencio: el registro es `stub.requests`
        pass

    def do_GET(self) -> None:  # noqa: N802 (API de http.server)
        if self.path == "/healthz":
            self._respond_json(200, {"ok": True})
        else:
            self._respond_json(404, {"error": {"message": "not found", "type": "invalid_request_error"}})

    def do_POST(self) -> None:  # noqa: N802
        if self.path.split("?")[0] != ROUTE:
            self._respond_json(404, {"error": {"message": "not found", "type": "invalid_request_error"}})
            return
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length > 0 else b"{}"
        try:
            payload = json.loads(raw)
        except json.JSONDecodeError:
            payload = {}
        # El pedido se registra antes de responder: cuenta aunque la conexión
        # se corte a mitad del stream (cancelación).
        self.stub.log_request(payload)
        if self.stub.mode == "refuse":
            self._respond_json(
                401,
                {
                    "error": {
                        "message": "Incorrect API key provided.",
                        "type": "invalid_request_error",
                        "code": "invalid_api_key",
                    }
                },
            )
            return
        if self.stub.mode == "chat":
            self._respond_sse(self.stub.next_reply(), include_usage=True, delay=0.004, size=24)
            return
        review_data = extract_review_data(payload)
        language = review_data.get("language") or "es"
        asked_repair = bool(review_data.get("repair"))
        broken = self.stub.mode == "repair" and not asked_repair
        review = build_review(
            review_data.get("prepared_diff") or "", language, broken=broken, repaired=asked_repair
        )
        delay = 1.0 if self.stub.mode == "slow" else 0.0
        include_usage = bool((payload.get("stream_options") or {}).get("include_usage"))
        self._respond_sse(json.dumps(review, ensure_ascii=False), include_usage=include_usage, delay=delay)

    # --- respuestas ----------------------------------------------------------------------
    def _respond_json(self, status: int, body: dict) -> None:
        data = json.dumps(body).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.finish_headers()
        try:
            self.wfile.write(data)
        except OSError:
            pass

    def _respond_sse(self, text: str, *, include_usage: bool, delay: float, size: int = 48) -> None:
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        self.finish_headers()
        try:
            # Fragmentos chicos: el borrador del panel crece de a poco.
            fragments = [text[i : i + size] for i in range(0, len(text), size)] or [text]
            for fragment in fragments:
                if delay:
                    time.sleep(delay)
                self.wfile.write(sse_event(chat_chunk(fragment, None)).encode("utf-8"))
                self.wfile.flush()
            self.wfile.write(sse_event(chat_chunk(None, "stop")).encode("utf-8"))
            if include_usage:
                self.wfile.write(
                    sse_event(chat_chunk(None, None, {"prompt_tokens": 220, "completion_tokens": 64})).encode("utf-8")
                )
            self.wfile.write(sse_event("[DONE]").encode("utf-8"))
            self.wfile.flush()
        except OSError:
            # El host canceló y cerró la conexión a mitad del stream: es el caso
            # esperado del modo `slow`; no es un error del servidor.
            pass

    def finish_headers(self) -> None:
        self.end_headers()
        self.close_connection = True


# --------------------------------------------------------------------------------------------
# Autoverificación: repite el pedido tal cual lo arma `boetos-provider` (system + usuario con
# `<review_data>` con los ángulos escapados) y valida la respuesta SSE de cada modo.
# --------------------------------------------------------------------------------------------
def host_like_request(endpoint: str, prepared_diff: str, *, with_repair: bool = False) -> str:
    data: dict = {"language": "es", "prepared_diff": prepared_diff}
    if with_repair:
        data["repair"] = {"previous_draft": "{}", "diagnostics": [{"kind": "unknown_reference", "field": "risks[0]"}]}
    framed = json.dumps(data).replace("<", "\\u003c").replace(">", "\\u003e")
    body = {
        "model": "stub-model",
        "messages": [
            {"role": "system", "content": "instrucciones"},
            {"role": "user", "content": f"<review_data>\n{framed}\n</review_data>"},
        ],
        "stream": True,
        "store": False,
        "max_completion_tokens": 2048,
        "stream_options": {"include_usage": True},
    }
    return json.dumps(body)


def parse_sse(raw: bytes) -> list[str]:
    events = []
    for block in raw.decode("utf-8").split("\n\n"):
        lines = [line[5:].lstrip(" ") for line in block.split("\n") if line.startswith("data:")]
        if lines:
            events.append("\n".join(lines))
    return events


def selftest() -> int:
    stub = StubProvider()
    stub.start()
    failures: list[str] = []
    prepared = (
        '<manifest>\nF1 "src/avisos.py" modified +2 -1\n</manifest>\n'
        '&lt;hunk id="F1:H1" file="F1" old_lines="1-4" new_lines="1-5"&gt;\n'
    )
    ok = stub.wait_ready()
    print(f"servidor: {stub.endpoint} listo={ok}")

    def post(body: str, headers: dict | None = None) -> tuple[int, str, bytes]:
        request = urllib.request.Request(  # noqa: S310 (loopback de prueba)
            stub.endpoint, data=body.encode("utf-8"), method="POST"
        )
        request.add_header("Content-Type", "application/json")
        request.add_header("Authorization", "Bearer SECRETO-QUE-NO-SE-REGISTRA")
        for key, value in (headers or {}).items():
            request.add_header(key, value)
        try:
            with urllib.request.urlopen(request, timeout=15) as response:  # noqa: S310
                return response.status, response.headers.get_content_type(), response.read()
        except urllib.error.HTTPError as error:
            return error.code, error.headers.get_content_type(), error.read()

    # modo ok: pedido sin `repair` → respuesta válida y registrada.
    stub.mode = "ok"
    status, ctype, raw = post(host_like_request(stub.endpoint, prepared))
    events = parse_sse(raw)
    chunks = [json.loads(event) for event in events if event != "[DONE]"]
    text = "".join(
        choice["delta"].get("content", "") for chunk in chunks for choice in chunk.get("choices", [])
    )
    review = json.loads(text)
    expect(status == 200 and ctype == "text/event-stream", f"ok: status={status} ctype={ctype}", failures)
    expect(events[-1] == "[DONE]", "ok: termina con [DONE]", failures)
    choices_chunks = [chunk for chunk in chunks if chunk.get("choices")]
    expect(choices_chunks[-1]["choices"][0]["finish_reason"] == "stop", "ok: finish_reason stop antes de [DONE]", failures)
    expect(any(c.get("usage") for c in chunks), "ok: chunk de usage con include_usage", failures)
    expect(review["language"] == "es" and review["risks"][0]["refs"] == ["F1:H1"], f"ok: refs {review}", failures)
    expect(review["summary"] == SUMMARY_OK, f"ok: resumen {review['summary']}", failures)
    expect(stub.count() == 1 and not stub.requests[0]["has_response_format"], f"ok: registro {stub.requests}", failures)
    expect("SECRETO" not in json.dumps(stub.requests), "nunca se registra Authorization", failures)

    # modo repair: primera respuesta rota (id inexistente); con `repair`, válida.
    stub.mode = "repair"
    status, _, raw = post(host_like_request(stub.endpoint, prepared))
    review = json.loads("".join(
        choice["delta"].get("content", "") for event in parse_sse(raw) if event != "[DONE]"
        for choice in json.loads(event).get("choices", [])
    ))
    expect(review["risks"][0]["refs"] == ["F9:H9"], f"repair 1: cita inexistente {review}", failures)
    expect(review["summary"] == SUMMARY_BROKEN, f"repair 1: resumen {review['summary']}", failures)
    status, _, raw = post(host_like_request(stub.endpoint, prepared, with_repair=True))
    review = json.loads("".join(
        choice["delta"].get("content", "") for event in parse_sse(raw) if event != "[DONE]"
        for choice in json.loads(event).get("choices", [])
    ))
    expect(review["risks"][0]["refs"] == ["F1:H1"], f"repair 2: refs válidas {review}", failures)
    expect(review["summary"] == SUMMARY_REPAIRED, f"repair 2: resumen {review['summary']}", failures)
    entries = stub.requests[-2:]
    expect(not entries[0]["has_repair"] and entries[1]["has_repair"], f"repair: registro {entries}", failures)

    # modo refuse: 401 con cuerpo de error de OpenAI.
    stub.mode = "refuse"
    status, ctype, raw = post(host_like_request(stub.endpoint, prepared))
    body = json.loads(raw)
    expect(status == 401 and ctype == "application/json", f"refuse: status={status} ctype={ctype}", failures)
    expect(body["error"]["code"] == "invalid_api_key", f"refuse: cuerpo {body}", failures)

    # modo slow: fragmentos espaciados; cortar la conexión a mitad no rompe el registro.
    stub.mode = "slow"
    start = time.monotonic()
    request = urllib.request.Request(stub.endpoint, data=host_like_request(stub.endpoint, prepared).encode(), method="POST")
    request.add_header("Content-Type", "application/json")
    with urllib.request.urlopen(request, timeout=15) as response:  # noqa: S310
        partial = response.read(64)  # lee un pedazo y corta
    elapsed = time.monotonic() - start
    expect(len(partial) > 0 and elapsed >= 0.9, f"slow: fragmentos demorados ({elapsed:.2f} s)", failures)
    expect(stub.count() == 5, f"registro de pedidos: {stub.count()} != 5", failures)

    stub.stop()
    if failures:
        for failure in failures:
            print(f"FALLO: {failure}")
        return 1
    print("selftest ok: 5 pedidos registrados, SSE y modos funcionan")
    return 0


def expect(condition: bool, message: str, failures: list[str]) -> None:
    if not condition:
        failures.append(message)


if __name__ == "__main__":
    if "--selftest" in sys.argv:
        raise SystemExit(selftest())
    stub = StubProvider()
    stub.start()
    print(json.dumps({"port": stub.port, "endpoint": stub.endpoint}), flush=True)
    try:
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        stub.stop()
