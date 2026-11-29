"""Regression checks for the legacy compact movement format."""
import struct
import unittest

from billy_client import CompactMovementChunk, MouthMovement


class CompactCommand(unittest.TestCase):
    def test_full_chunk_preserves_the_last_movement(self):
        movements = [MouthMovement(i * 100, i % 2 == 0, 200, 250)
                     for i in range(10)]
        data = CompactMovementChunk(2, 3, movements).to_bytes()
        self.assertEqual(len(data), 106)
        self.assertEqual(struct.unpack_from("<HHBB", data), (2, 3, 10, 0))
        self.assertEqual(struct.unpack_from("<IHBB2s", data, 96),
                         (900, 250, 200, 0, b"\0\0"))

    def test_partial_and_empty_chunks_pad_unused_movements(self):
        for movements in [[], [MouthMovement(100, True, 200, 250)]]:
            data = CompactMovementChunk(0, 1, movements).to_bytes()
            self.assertEqual(len(data), 106)
            self.assertEqual(data[4], len(movements))
            self.assertEqual(data[6 + len(movements) * 10:],
                             bytes((10 - len(movements)) * 10))
