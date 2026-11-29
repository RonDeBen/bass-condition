import argparse
import io
import json
import socket
import socketserver
import struct
import tempfile
import threading
import unittest
import wave
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

import audio_spike as spike


class Trial:
    def __init__(self):
        self.id = 0
        self.total = 0
        self.received = 0
        self.state = "Idle"
        self.payload = bytearray()
        self.full_once = True
        self.drain_polls = 0

    def ingest(self, body):
        playback_id, first = struct.unpack("<II", body[:8])
        if playback_id != self.id or first != self.received:
            return 409
        if self.full_once:
            self.full_once = False
            return 429
        self.payload.extend(body[8:])
        self.received += (len(body) - 8) // 2
        self.state = "Draining" if self.received == self.total else "Playing"
        return 200

    def status(self):
        if self.state == "Draining":
            self.drain_polls += 1
            if self.drain_polls == 3:
                self.state = "Complete"
        return {"playback_id": self.id, "state": self.state,
                "submitted_frames": self.received}


@contextmanager
def fixture():
    trial = Trial()

    class Http(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            self.reply(200, trial.status())

        def do_POST(self):
            length = int(self.headers["Content-Length"])
            body = self.rfile.read(length)
            if len(body) != length:
                trial.state = "Error"
                return
            if self.path.startswith("/audio/begin"):
                version, rate, channels, bits, total = struct.unpack("<IIHHI", body)
                if (version, rate, channels, bits) != (1, 16000, 1, 16):
                    self.reply(400, {})
                    return
                trial.id += 1
                trial.total = total
                trial.received = 0
                trial.payload.clear()
                trial.state = "Prefill"
                trial.drain_polls = 0
                self.reply(200, {"playback_id": trial.id, "slots": 2})
            elif self.path == "/audio/stop":
                trial.state = "Stopped"
                self.reply(202, {"stop_requested": True})
            else:
                status = trial.ingest(body)
                self.reply(status, {"queued": status == 200})

        def reply(self, status, body):
            encoded = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)

    class Tcp(socketserver.BaseRequestHandler):
        def handle(self):
            stream = self.request
            stream.settimeout(2)
            playback_id, = struct.unpack("<I", spike.recv_exact(stream, 4))
            self.ack(200 if playback_id == trial.id else 409)
            try:
                while trial.received < trial.total:
                    length, = struct.unpack("<I", spike.recv_exact(stream, 4))
                    body = spike.recv_exact(stream, length)
                    self.ack(trial.ingest(body))
            except (ConnectionError, OSError):
                trial.state = "Error"

        def ack(self, status):
            # Force the sender to assemble a fragmented acknowledgment.
            for byte in struct.pack("<I", status):
                self.request.sendall(bytes([byte]))

    http = ThreadingHTTPServer(("127.0.0.1", 0), Http)
    tcp = socketserver.TCPServer(("127.0.0.1", 0), Tcp)
    threads = [threading.Thread(target=server.serve_forever) for server in (http, tcp)]
    for thread in threads:
        thread.start()
    try:
        yield trial, http.server_port, tcp.server_address[1]
    finally:
        for server in (http, tcp):
            server.shutdown()
            server.server_close()
        for thread in threads:
            thread.join()


def wav_file(path, frames=4096 * 7 + 3):
    pcm = struct.pack("<h", -2048) * frames
    with wave.open(str(path), "wb") as target:
        target.setparams((1, 2, 16000, frames, "NONE", "not compressed"))
        target.writeframes(pcm)
    return pcm


class AudioSpikeTests(unittest.TestCase):
    def test_http_and_tcp_same_clip_larger_than_pool_full_retry_and_final_drain(self):
        for transport in ("http", "tcp"):
            with self.subTest(transport=transport), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "speech-fixture.wav"
                expected = wav_file(path)
                with fixture() as (trial, http_port, tcp_port):
                    args = self.args(path, transport, http_port, tcp_port)
                    for _ in range(2):
                        report = {}
                        spike.run(args, report)
                        self.assertEqual(trial.payload, expected)
                        self.assertEqual(report["result"], "complete")
                        self.assertEqual(report["final"]["state"], "Complete")
                        self.assertGreaterEqual(report["final_ack_to_complete_ms"], 20)
                        self.assertGreater(report["payload_goodput_bytes_s"], 0)
                        self.assertEqual(len(report["acknowledgments"]), 8)
                    self.assertEqual(trial.id, 2)

    def test_partial_wav_payload_is_rejected_on_read(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "bad.wav"
            wav_file(path, 100)
            with open(path, "r+b") as target:
                target.truncate(path.stat().st_size - 2)
            source = wave.open(str(path), "rb")
            with source, self.assertRaisesRegex(ValueError, "Truncated WAV"):
                spike.pcm_block(source, 100, 1)

    def test_format_gain_and_wire_contract(self):
        data = io.BytesIO()
        with wave.open(data, "wb") as target:
            target.setparams((1, 2, 16000, 2, "NONE", "not compressed"))
            target.writeframes(struct.pack("<hh", -32768, 32767))
        data.seek(0)
        with wave.open(data, "rb") as source:
            self.assertEqual(spike.validate_wav(source), 2)
            self.assertEqual(spike.pcm_block(source, 2, .125), struct.pack("<hh", -4096, 4096))
        self.assertEqual(spike.begin_body(5), struct.pack("<IIHHI", 1, 16000, 1, 16, 5))
        self.assertEqual(spike.block_body(4, 8, b"\x00\x80"),
                         struct.pack("<IIh", 4, 8, -32768))
        for payload in (b"", b"x", bytes(8194)):
            with self.assertRaises(ValueError):
                spike.block_body(1, 0, payload)
        data.seek(0)
        with wave.open(data, "rb") as source:
            source._framerate = 48000
            with self.assertRaises(ValueError):
                spike.validate_wav(source)

    def test_only_definite_queue_full_retries_not_uncertain_acceptance(self):
        for error in (TimeoutError("uncertain"), ConnectionError("lost ack"),
                      spike.Rejected(409, "duplicate")):
            with self.subTest(error=error), patch.object(spike.time, "sleep"):
                calls = []

                def send():
                    calls.append(1)
                    raise error

                with self.assertRaises(type(error)):
                    spike.retry_full(send)
                self.assertEqual(len(calls), 1)
        responses = iter((429, 429, 200))

        def full_then_success():
            status = next(responses)
            if status != 200:
                raise spike.Rejected(status, "")

        with patch.object(spike.time, "sleep"):
            self.assertEqual(spike.retry_full(full_then_success), 2)

    def test_stop_is_explicit_failure_and_closes_tcp(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "stop.wav"
            wav_file(path)
            with fixture() as (_, http_port, tcp_port):
                args = self.args(path, "tcp", http_port, tcp_port)
                args.stop_after = 2
                report = {}
                with self.assertRaisesRegex(RuntimeError, "Injected stop"):
                    spike.run(args, report)
                self.assertIn("stop_request_ms", report)
                self.assertIn(report["final"]["state"], ("Error", "Stopped"))
                self.assertNotIn("result", report)

    def test_truncated_tcp_is_not_reported_as_complete(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "truncated.wav"
            wav_file(path)
            with fixture() as (_, http_port, tcp_port):
                args = self.args(path, "tcp", http_port, tcp_port)
                args.truncate_after = 2
                report = {}
                with self.assertRaisesRegex(RuntimeError, "Injected truncated"):
                    spike.run(args, report)
                self.assertNotEqual(report["final"]["state"], "Complete")
                self.assertNotIn("result", report)

    def test_truncated_http_body_is_not_reported_as_complete(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "truncated.wav"
            wav_file(path)
            with fixture() as (_, http_port, tcp_port):
                args = self.args(path, "http", http_port, tcp_port)
                args.truncate_after = 2
                report = {}
                with self.assertRaisesRegex(RuntimeError, "Injected truncated"):
                    spike.run(args, report)
                self.assertNotEqual(report["final"]["state"], "Complete")
                self.assertNotIn("result", report)

    def test_tcp_response_eof_is_uncertain(self):
        class Ended:
            def recv(self, _):
                return b""
        with self.assertRaisesRegex(ConnectionError, "uncertain"):
            spike.tcp_ack(Ended())

    @staticmethod
    def args(path, transport, http_port, tcp_port):
        return argparse.Namespace(
            wav=str(path), host="127.0.0.1", transport=transport,
            control_port=http_port, upload_port=http_port, tcp_port=tcp_port,
            gain=1, delay_ms=0, delay_every=1, truncate_after=None, stop_after=None,
        )


if __name__ == "__main__":
    unittest.main()
