"""Deterministic checks for the hosted stability analyzer."""
import runpy
import tempfile
import unittest
from pathlib import Path

analyzer = runpy.run_path(str(Path(__file__).with_name("measure-sync.py")))


class SyncTests(unittest.TestCase):
    def test_missing_pulse_does_not_shift_later_matches(self):
        offsets = analyzer["match_markers"](
            [100_000, 1_100_000, 2_100_000], [90_000, 2_120_000]
        )
        self.assertEqual(offsets, [-10_000, 20_000])

    def test_internal_marker_loss_and_transient_drift(self):
        report = analyzer["marker_report"](
            [0, 1_000_000, 2_000_000, 3_000_000],
            [10_000, 1_940_000, 3_010_000],
        )
        self.assertEqual(report["paired"], 3)
        self.assertEqual(report["audio_gaps"], 1)
        self.assertEqual(report["video_gaps"], 0)
        self.assertEqual(report["worst_drift_pair"], 2)
        self.assertEqual(report["worst_drift_us"], 70_000)
        self.assertEqual(report["worst_audio_minus_video_us"], -60_000)
        self.assertEqual(report["last_audio_minus_video_us"], 10_000)

    def test_missing_and_repeated_frames_cannot_cancel(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "ids"
            for ids, valid in [
                ([1799, 0, 1], True),
                ([1, 1, 3], False),
                ([3, 2, 1], False),
                ([1799, 1800, 1], False),
            ]:
                with self.subTest(ids=ids):
                    path.write_bytes(b"".join(
                        bytes(255 if n & (1 << i) else 0 for i in range(11)) + b"\xff"
                        for n in ids
                    ))
                    self.assertEqual(analyzer["count_frame_ids"](path, 3), valid)


if __name__ == "__main__":
    unittest.main()
