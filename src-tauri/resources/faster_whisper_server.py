"""Servidor local de reconocimiento de voz con faster-whisper para Boetos.

Lo lanza la app en 127.0.0.1 y habla el mismo protocolo que `whisper-server` de
whisper.cpp: `POST /inference` con un formulario multipart (`file`, `language`)
y respuesta JSON `{"text": "..."}`. Requiere `pip install faster-whisper`.
Uso: python faster_whisper_server.py --model base --port 8123
"""
import argparse
import io
import wave
import json
from email.parser import BytesParser
from email.policy import default
from http.server import BaseHTTPRequestHandler, HTTPServer

import numpy as np
from faster_whisper import WhisperModel


def decode(audio: bytes):
    """WAV PCM de 16 bits a muestras float32 mono (lo que envía Boetos); otro formato lo decodifica faster-whisper."""
    try:
        with wave.open(io.BytesIO(audio)) as wav:
            if wav.getsampwidth() == 2 and wav.getnchannels() == 1 and wav.getframerate() == 16000:
                return np.frombuffer(wav.readframes(wav.getnframes()), dtype=np.int16).astype(np.float32) / 32768.0
    except wave.Error:
        pass
    return io.BytesIO(audio)


def parse_form(content_type: str, body: bytes) -> dict:
    """Extrae los campos de un multipart/form-data con la biblioteca estándar."""
    message = BytesParser(policy=default).parsebytes(
        b"Content-Type: " + content_type.encode() + b"\r\nMIME-Version: 1.0\r\n\r\n" + body
    )
    fields = {}
    for part in message.iter_parts():
        name = part.get_param("name", header="content-disposition")
        if name:
            fields[name] = part.get_payload(decode=True)
    return fields


def main() -> None:
    args = argparse.ArgumentParser()
    args.add_argument("--model", default="base")
    args.add_argument("--port", type=int, required=True)
    options = args.parse_args()
    model = WhisperModel(options.model, device="cpu", compute_type="int8")

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):  # sin ruido en consola
            pass

        def do_POST(self):
            try:
                size = int(self.headers.get("Content-Length", "0"))
                form = parse_form(self.headers.get("Content-Type", ""), self.rfile.read(size))
                audio = form.get("file")
                if not audio:
                    raise ValueError("falta el archivo de audio")
                language = (form.get("language") or b"auto").decode()
                segments, _ = model.transcribe(
                    decode(audio),
                    language=None if language in ("", "auto") else language.split("-")[0],
                    temperature=0.0,
                    vad_filter=True,
                )
                text = "".join(segment.text for segment in segments).strip()
                payload, status = json.dumps({"text": text}).encode(), 200
            except Exception as error:  # el cliente solo necesita saber que falló
                payload, status = json.dumps({"error": str(error)}).encode(), 400
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    HTTPServer(("127.0.0.1", options.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
