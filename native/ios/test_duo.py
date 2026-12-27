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

    def advance(self, seconds):
        self.elapsed += seconds

    def collect(self, switch_at, timeout):
        def run(args, **kwargs):
            if args[0] == "ps":
                output = b"OKXNative"
            elif args[:3] == ("hinge", "--json", "posture"):
                state = sample(self.elapsed >= switch_at)
                # The Slint window can resize later than the screen switch.
                self.frame.write_text(json.dumps(sample(self.elapsed >= switch_at + 4)["ui"]))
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
            return duo["capture_frame"](INNER, self.stem, PID, 9, self.frame, "check-visibility", timeout)

    def test_display_takes_more_than_thirty_seconds_then_layout_catches_up(self):
        self.assertEqual(self.collect(switch_at=44, timeout=60), 10)
        self.assertEqual(self.screenshots, [48])
        state = json.loads(self.stem.with_suffix(".json").read_text())
        self.assertEqual(state["display"], "inner")
        self.assertTrue(state["ui"]["wide"])

    def test_angle_alone_can_never_pass(self):
        with self.assertRaisesRegex(TimeoutError, "still on cover"):
            self.collect(switch_at=1000, timeout=60)
        self.assertEqual(self.screenshots, [])
        self.assertFalse(self.stem.with_suffix(".json").exists())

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


if __name__ == "__main__":
    unittest.main()
