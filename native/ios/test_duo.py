"""Offline regression tests for the Duo capture gate. No simulator or sleep required."""
import json
import runpy
import subprocess
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

duo = runpy.run_path(str(Path(__file__).with_name("verify-duo.py")))
INNER = duo["POSES"][1]
PID = 42


def sample(inner=True):
    name = "inner" if inner else "cover"
    return {
        "angle": 180, "active": name,
        "displays": [
            {"id": 1, "name": "cover", "size": [1398, 2034], "active": not inner, "backlight": "activeOn"},
            {"id": 3, "name": "inner", "size": [2007, 2853], "active": inner, "backlight": "activeOn"},
        ],
        "ui": {
            "serial": 10, "pid": PID, "local": True, "page": 0, "wide": inner, "chart": inner,
            "width": 951 if inner else 466, "height": 669 if inner else 678, "scale": 3,
            "searchPreserved": True, "edgeBack": True,
            "panes": {"x": 14, "leftWidth": 434.5, "rightOffset": 488.5, "rightWidth": 356.5}
            if inner else {"x": 14, "leftWidth": 360, "rightOffset": 0, "rightWidth": 360},
        },
    }


class DuoCaptureTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.stem = Path(directory.name) / "Duo-02-market-inner"
        self.frame = Path(directory.name) / "frame.json"
        self.elapsed = 0
        self.screenshots = []
        self.moves = []
        self.reads = 0

    def advance(self, seconds):
        self.elapsed += seconds

    def collect(self, switch_at, timeout, *, drive=False, angle_at=0, lost_reply=False, slow_read=False):
        def run(args, **kwargs):
            if args[:3] == ["hinge", "-t", "0"]:
                self.moves.append((self.elapsed, args[3]))
                if lost_reply and len(self.moves) == 1:
                    raise subprocess.TimeoutExpired(args, kwargs["timeout"])
                output = None
            elif args[0] == "ps":
                output = b"OKXNative"
            elif args[:3] == ("hinge", "--json", "posture"):
                self.reads += 1
                if slow_read and self.reads == 1:
                    self.advance(kwargs["timeout"])
                    raise subprocess.TimeoutExpired(args, kwargs["timeout"])
                state = sample(self.elapsed >= switch_at)
                state["angle"] = 180 if self.elapsed >= angle_at else 0
                # The Slint window can resize later than the screen switch.
                ui = sample(self.elapsed >= switch_at + 4)["ui"]
                ui["serial"] = 9 + self.reads
                self.frame.write_text(json.dumps(ui))
                output = json.dumps(dict(state, activeDisplay=state["active"]))
            elif args[:3] == ("hinge", "--json", "screenshot"):
                self.screenshots.append(self.elapsed)
                output = json.dumps({"display": "inner"})
            else:
                self.assertEqual(args[0], "check-visibility")
                output = None
            return subprocess.CompletedProcess(args, 0, stdout=output)

        with patch.object(time, "monotonic", lambda: self.elapsed), patch.object(time, "sleep", self.advance), \
             patch.object(subprocess, "run", run), \
             patch.dict(duo["capture_frame"].__globals__, check_image=lambda *args: None):
            if drive:
                duo["move_hinge"](INNER)
            return duo["capture_frame"](INNER, self.stem, PID, 9, self.frame, "check-visibility",
                                        timeout, awaiting_angle=drive)

    def test_display_takes_more_than_thirty_seconds_then_layout_catches_up(self):
        serial = self.collect(switch_at=44, timeout=60)
        self.assertEqual(self.screenshots, [48])
        state = json.loads(self.stem.with_suffix(".json").read_text())
        self.assertEqual(serial, state["ui"]["serial"])
        self.assertEqual(state["display"], "inner")
        self.assertTrue(state["ui"]["wide"])

    def test_angle_alone_can_never_pass(self):
        with self.assertRaisesRegex(TimeoutError, "still on cover"):
            self.collect(switch_at=1000, timeout=60)
        self.assertEqual(self.screenshots, [])
        self.assertFalse(self.stem.with_suffix(".json").exists())

    def test_open_reply_times_out_but_angle_arrives_before_display(self):
        self.collect(switch_at=44, timeout=60, drive=True, lost_reply=True)
        self.assertEqual(self.moves, [(0, "open")])
        self.assertEqual(self.screenshots, [48])

    def test_wrong_angle_gets_one_retry_then_needs_a_new_frame(self):
        self.collect(switch_at=32, timeout=60, drive=True, angle_at=32, lost_reply=True)
        self.assertEqual(self.moves, [(0, "open"), (30, "open")])
        self.assertEqual(self.screenshots, [36])

    def test_stuck_angle_cannot_pass_or_retry_forever(self):
        with self.assertRaisesRegex(TimeoutError, "wrong hinge angle"):
            self.collect(switch_at=0, timeout=75, drive=True, angle_at=1000, lost_reply=True)
        self.assertEqual(self.moves, [(0, "open"), (30, "open")])
        self.assertEqual(self.screenshots, [])
        self.assertFalse(self.stem.with_suffix(".json").exists())

    def test_slow_posture_read_does_not_consume_the_whole_budget(self):
        serial = self.collect(switch_at=0, timeout=120, drive=True, slow_read=True)
        self.assertEqual(self.moves, [(0, "open")])
        self.assertEqual(self.screenshots, [92])
        self.assertEqual(serial, 12)

    def test_unavailable_hinge_is_a_hard_failure(self):
        with patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "hinge")):
            with self.assertRaises(subprocess.CalledProcessError):
                duo["move_hinge"](INNER)

    def test_live_capture_rejects_state_loss_and_restarts(self):
        for field, value in (("pid", PID + 1), ("serial", 9), ("chart", False), ("searchPreserved", False),
                             ("edgeBack", False), ("local", False), ("wide", False), ("page", 1)):
            state = sample()
            state["ui"][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                duo["check_frame"](INNER, state, PID, 9, live=True)
        state = sample()
        state["ui"].update(page=1, draftPreserved=False)
        with self.assertRaisesRegex(ValueError, "quantity"):
            duo["check_frame"](duo["POSES"][4], state, PID, 9, live=True)

    def test_window_size_alone_cannot_hide_a_stale_split(self):
        for field, value in (("rightOffset", 420), ("rightWidth", 510), ("leftWidth", 280), ("x", 45)):
            state = sample()
            state["ui"]["panes"][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                duo["check_frame"](INNER, state, PID, 9, live=True)
        cover = sample(False)
        cover["angle"] = 0
        duo["check_frame"](duo["POSES"][0], cover, PID, 9, live=True)
        cover["ui"]["panes"]["rightOffset"] = 12
        with self.assertRaisesRegex(ValueError, "one column"):
            duo["check_frame"](duo["POSES"][0], cover, PID, 9, live=True)
        old = sample()
        del old["ui"]["panes"]
        duo["check_frame"](INNER, old, PID, 9)


if __name__ == "__main__":
    unittest.main()
