"""Cross-language v1 conformance using synthetic signed PCM only."""
import json
import struct
import unittest
from pathlib import Path

import audio_spike

FIXTURES = Path(__file__).resolve().parent.parent / "fixtures" / "audio-v1"


class Contract(unittest.TestCase):
    def test_binary(self):
        self.assertEqual(audio_spike.begin_body(5),
                         bytes.fromhex((FIXTURES / "begin.hex").read_text()))
        pcm = struct.pack("<5h", -32768, -1, 0, 1, 32767)
        self.assertEqual(audio_spike.block_body(7, 0, pcm),
                         bytes.fromhex((FIXTURES / "chunk.hex").read_text()))

    def test_json(self):
        info = json.loads((FIXTURES / "begin.json").read_text())
        self.assertEqual((info["playback_id"], info["prefill_frames"]), (7, 5))
        final = json.loads((FIXTURES / "status.json").read_text())
        self.assertEqual(final["state"], "Complete")
        self.assertEqual(final["received_frames"], final["submitted_frames"])
        self.assertTrue(json.loads((FIXTURES / "queued.json").read_text())["queued"])
        self.assertTrue(json.loads((FIXTURES / "stop.json").read_text())["stop_requested"])
