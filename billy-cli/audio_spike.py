#!/usr/bin/env python3
"""Bounded experimental PCM WAV sender. No decoding, motors, or auto-resume."""

import argparse
import hashlib
import http.client
import json
import socket
import struct
import sys
import time
import wave
from contextlib import closing

RATE = 16000
BLOCK_BYTES = 8192


class Rejected(RuntimeError):
    def __init__(self, status, body):
        super().__init__(f"Rejected ({status}): {body}")
        self.status = status


def http_request(host, port, path, body=None, timeout=2):
    with closing(http.client.HTTPConnection(host, port, timeout=timeout)) as connection:
        connection.request("GET" if body is None else "POST", path, body,
                           {"Content-Type": "application/octet-stream",
                            "Connection": "close"})
        response = connection.getresponse()
        data = response.read(8193)
        if len(data) > 8192:
            raise RuntimeError("Oversized HTTP response")
        if not 200 <= response.status < 300:
            raise Rejected(response.status, data.decode(errors="replace"))
        return json.loads(data)


def recv_exact(stream, size):
    data = bytearray()
    deadline = time.monotonic() + 2
    while len(data) < size:
        if time.monotonic() >= deadline:
            raise TimeoutError("TCP response deadline")
        block = stream.recv(size - len(data))
        if not block:
            raise ConnectionError("Premature TCP EOF; acceptance is uncertain")
        data.extend(block)
    return bytes(data)


def tcp_ack(stream):
    status, = struct.unpack("<I", recv_exact(stream, 4))
    if status != 200:
        raise Rejected(status, "TCP block not queued")


def validate_wav(source):
    if (source.getcomptype(), source.getnchannels(), source.getsampwidth(),
            source.getframerate()) != ("NONE", 1, 2, RATE):
        raise ValueError("Requires uncompressed signed 16-bit LE, 16000 Hz mono WAV")
    frames = source.getnframes()
    if not 0 < frames <= 0xFFFFFFFF:
        raise ValueError("WAV source frame count must fit a nonzero u32")
    return frames


def pcm_block(source, frames, gain):
    data = source.readframes(frames)
    if len(data) != frames * 2:
        raise ValueError("Truncated WAV payload")
    if gain == 1:
        return data
    samples = struct.unpack(f"<{frames}h", data)
    return struct.pack(f"<{frames}h", *(round(value * gain) for value in samples))


def begin_body(total):
    return struct.pack("<IIHHI", 1, RATE, 1, 16, total)


def block_body(playback_id, first, pcm):
    if not pcm or len(pcm) > BLOCK_BYTES or len(pcm) % 2:
        raise ValueError("Invalid PCM block length")
    return struct.pack("<II", playback_id, first) + pcm


def retry_full(send, timeout=5):
    deadline = time.monotonic() + timeout
    retries = 0
    while True:
        try:
            send()
            return retries
        except Rejected as error:
            if error.status != 429 or time.monotonic() >= deadline:
                raise
            retries += 1
            time.sleep(0.01)
        # Timeouts/connection failures are deliberately never retried.


def distribution(values):
    ordered = sorted(values)
    if not ordered:
        return {}
    return {name: ordered[min(len(ordered) - 1, round((len(ordered) - 1) * fraction))]
            for name, fraction in [("p50", .5), ("p95", .95), ("p99", .99), ("max", 1)]}


def run(args, report):
    with wave.open(args.wav, "rb") as source:
        total = validate_wav(source)
        report.update(transport=args.transport, frames=total, rate=RATE, gain=args.gain,
                      delay_ms=args.delay_ms, delay_every=args.delay_every,
                      pcm_sha256=None, acknowledgments=[], status_samples=[])
        route = "/audio/begin" if args.transport == "http" else "/audio/begin-tcp"
        info = http_request(args.host, args.control_port, route, begin_body(total))
        playback_id = info["playback_id"]
        report["begin"] = info
        report["playback_id"] = playback_id
        stream = None
        digest = hashlib.sha256()
        started = time.monotonic()
        last_ack = started
        first = 0
        number = 0
        try:
            if args.transport == "tcp":
                stream = socket.create_connection((args.host, args.tcp_port), timeout=2)
                stream.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
                stream.sendall(struct.pack("<I", playback_id))
                tcp_ack(stream)
            while first < total:
                number += 1
                frames = min(BLOCK_BYTES // 2, total - first)
                pcm = pcm_block(source, frames, args.gain)
                digest.update(pcm)
                body = block_body(playback_id, first, pcm)
                injected = args.delay_ms if number > 1 and number % args.delay_every == 0 else 0
                if injected:
                    time.sleep(injected / 1000)
                if args.truncate_after == number:
                    if stream is not None:
                        stream.sendall(struct.pack("<I", len(body)) + body[:len(body) // 2])
                        stream.close()
                        stream = None
                    else:
                        with closing(socket.create_connection(
                                (args.host, args.upload_port), timeout=2)) as raw:
                            header = (f"POST /audio/chunk HTTP/1.1\r\nHost: {args.host}\r\n"
                                      f"Content-Length: {len(body)}\r\n"
                                      "Connection: close\r\n\r\n").encode()
                            raw.sendall(header + body[:len(body) // 2])
                    raise RuntimeError(f"Injected truncated block {number}; explicit retry required")

                def send():
                    if stream is None:
                        http_request(args.host, args.upload_port, "/audio/chunk", body)
                    else:
                        stream.sendall(struct.pack("<I", len(body)) + body)
                        tcp_ack(stream)

                before = time.monotonic()
                retries = retry_full(send)
                accepted = time.monotonic()
                report["acknowledgments"].append({
                    "first_frame": first, "bytes": len(pcm),
                    "ack_ms": (accepted - before) * 1000,
                    "gap_ms": (accepted - last_ack) * 1000,
                    "queue_full_retries": retries, "injected_delay_ms": injected,
                })
                last_ack = accepted
                first += frames
                before = time.monotonic()
                status = http_request(args.host, args.control_port, "/audio/status")
                report["status_samples"].append({
                    "elapsed_ms": (time.monotonic() - started) * 1000,
                    "request_ms": (time.monotonic() - before) * 1000, "status": status,
                })
                if status["playback_id"] != playback_id:
                    raise RuntimeError("Playback identity changed")
                if status["state"] in ("Error", "Stopped"):
                    raise RuntimeError(f"Playback terminated: {status}")
                if args.stop_after == number:
                    raise RuntimeError(f"Injected stop after block {number}")

            transfer_time = time.monotonic() - started
            report["transfer_seconds"] = transfer_time
            report["payload_goodput_bytes_s"] = first * 2 / transfer_time
            report["pcm_sha256"] = digest.hexdigest()
            # EOF accepted does not mean audio has drained.
            deadline = time.monotonic() + total / RATE + 5
            while time.monotonic() < deadline:
                before = time.monotonic()
                status = http_request(args.host, args.control_port, "/audio/status")
                report["status_samples"].append({
                    "elapsed_ms": (time.monotonic() - started) * 1000,
                    "request_ms": (time.monotonic() - before) * 1000, "status": status,
                })
                if status["playback_id"] != playback_id:
                    raise RuntimeError("Playback identity changed during drain")
                if status["state"] == "Complete":
                    if status["submitted_frames"] != total:
                        raise RuntimeError("Invalid completion frame count")
                    report["final"] = status
                    report["final_ack_to_complete_ms"] = (time.monotonic() - last_ack) * 1000
                    report["result"] = "complete"
                    return
                if status["state"] in ("Error", "Stopped"):
                    raise RuntimeError(f"Playback terminated during drain: {status}")
                time.sleep(.02)
            raise TimeoutError("Playback completion deadline")
        except Exception:
            before = time.monotonic()
            try:
                http_request(args.host, args.control_port, "/audio/stop",
                             struct.pack("<I", playback_id))
                report["stop_request_ms"] = (time.monotonic() - before) * 1000
                deadline = time.monotonic() + 3
                while time.monotonic() < deadline:
                    status = http_request(args.host, args.control_port, "/audio/status")
                    report["final"] = status
                    if status["state"] in ("Stopped", "Error", "Complete"):
                        report["stop_terminal_ms"] = (time.monotonic() - before) * 1000
                        break
                    time.sleep(.02)
                else:
                    report["cleanup_error"] = "Stop cleanup deadline"
            except Exception as cleanup_error:
                report["cleanup_error"] = str(cleanup_error)
                print(f"Stop/status cleanup failed: {cleanup_error}", file=sys.stderr)
            raise
        finally:
            if stream is not None:
                stream.close()
            report["ack_ms"] = distribution([a["ack_ms"] for a in report["acknowledgments"]])
            report["gap_ms"] = distribution([a["gap_ms"] for a in report["acknowledgments"]])
            report["status_ms"] = distribution([s["request_ms"] for s in report["status_samples"]])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wav")
    parser.add_argument("--host", required=True)
    parser.add_argument("--transport", choices=("http", "tcp"), default="http")
    parser.add_argument("--control-port", type=int, default=8080)
    parser.add_argument("--upload-port", type=int, default=8081)
    parser.add_argument("--tcp-port", type=int, default=8082)
    parser.add_argument("--gain", type=float, default=.125)
    parser.add_argument("--delay-ms", type=float, default=0)
    parser.add_argument("--delay-every", type=int, default=1)
    parser.add_argument("--truncate-after", type=int)
    parser.add_argument("--stop-after", type=int)
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--report", help="Write JSON trial receipts here (outside tracked files)")
    args = parser.parse_args()
    if not 0 <= args.gain <= 1 or not 0 <= args.delay_ms <= 10000:
        parser.error("gain must be 0..1 and delay-ms 0..10000")
    if args.delay_every < 1 or args.repeat < 1:
        parser.error("delay-every and repeat must be positive")
    for value in [args.truncate_after, args.stop_after]:
        if value is not None and value < 1:
            parser.error("injection block numbers must be positive")
    reports = []
    failed = False
    for _ in range(args.repeat):
        report = {}
        reports.append(report)
        try:
            run(args, report)
        except (OSError, ValueError, RuntimeError, wave.Error, http.client.HTTPException) as error:
            report.update(result="failed", error=str(error))
            print(str(error), file=sys.stderr)
            failed = True
            break
    output = json.dumps(reports, indent=2)
    if args.report:
        with open(args.report, "w", encoding="utf-8") as target:
            target.write(output + "\n")
    print(output)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
