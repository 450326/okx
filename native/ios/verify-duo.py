"""Check each transition against the simulator, the actual PNG and the Slint event loop."""
import argparse
import json
import struct
import subprocess
import time
from pathlib import Path

POSES = (
    ("01-market-cover", 0, 0),
    ("02-market-inner", 180, 0),
    ("03-market-refold", 0, 0),
    ("04-trade-cover", 0, 1),
    ("05-trade-inner", 180, 1),
    ("06-trade-half", 90, 1),
    ("07-trade-refold", 0, 1),
)


def require(condition, name, reason):
    if not condition:
        raise ValueError(f"{name}: {reason}")


def check_frame(pose, state, pid, previous, live=False):
    name, angle, page = pose
    ui = state["ui"]
    require(state["angle"] is not None and abs(state["angle"] - angle) < 1, name, "wrong hinge angle")
    displays = state["displays"]
    require(len(displays) == 2 and len({d["id"] for d in displays}) == 2, name, "expected two distinct displays")
    active = [d for d in displays if d["active"]]
    require(len(active) == 1 and active[0]["name"] == state["active"], name, "no unique active display")
    panel = active[0]
    require(panel["backlight"] != "off", name, "inactive display")
    require(ui["pid"] == pid and ui["serial"] > previous, name, "restarted app or stale frame")
    require(ui["local"] and ui["page"] == page and ui["searchPreserved"], name, "lost market search or page")
    # Older saved reports predate the gesture probe. New captures must include it.
    if live or "edgeBack" in ui:
        require(ui.get("edgeBack") is True, name, "edge back gesture check failed")
    if page == 1:
        require(ui["draftPreserved"] and ui["chart"], name, "lost chart, limit price or quantity")
    if angle in (0, 180):
        inner = angle == 180
        other = next(d for d in displays if d["id"] != panel["id"])
        other_area = other["size"][0] * other["size"][1]
        area = panel["size"][0] * panel["size"][1]
        require(area != other_area and (area > other_area) == inner,
                name, f"angle {angle}°, still on {panel['name']} {panel['size']}")
        require(ui["wide"] == inner, name, "expected two panes inside and one on the cover")
        if page == 0:
            require(ui["chart"] == inner, name, "market chart layout did not follow the screen")
    window = sorted([ui["width"] * ui["scale"], ui["height"] * ui["scale"]])
    require(len(panel["size"]) == 2 and all(abs(a-b) <= 3 for a, b in zip(sorted(panel["size"]), window)),
            name, f"window {window} does not fill display {panel['size']}")
    return panel


def check_image(name, panel, display, path):
    require(panel["name"] == display, name, "wrong screenshot display")
    with path.open("rb") as image:
        header = image.read(24)
    require(header[:8] == b"\x89PNG\r\n\x1a\n" and header[12:16] == b"IHDR", name, "invalid PNG")
    pixels = sorted(struct.unpack(">II", header[16:24]))
    require(pixels == sorted(panel["size"]), name, "image dimensions differ from active display")
    return pixels


def verify(directory, pid):
    serial = 0
    panels = {}
    for pose in POSES:
        name, angle, _ = pose
        stem = directory / ("Duo-" + name)
        state = json.loads(stem.with_suffix(".json").read_text())
        panel = check_frame(pose, state, pid, serial)
        pixels = check_image(name, panel, state["display"], stem.with_suffix(".png"))
        ui = state["ui"]
        serial = ui["serial"]
        if angle in (0, 180):
            key = (panel["id"], pixels)
            require(panels.setdefault(angle, key) == key, name, "return to a different panel")
        print(f"{name}  {angle}°  {panel['name']}  {pixels}  frame={serial}  wide={ui['wide']}")
    require(panels[0][0] != panels[180][0] and panels[0][1] != panels[180][1], "cycle", "no display change")


def capture_frame(pose, stem, pid, previous, frame, visible, timeout=240):
    """Poll the actual panel and the UI without reissuing the fold or relaunching the app."""
    name = pose[0]
    deadline = time.monotonic() + timeout
    image = stem.with_suffix(".png")

    def run(*args, output=None):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError(f"{name}: time budget exhausted before {args[0]}")
        return subprocess.run(args, check=True, stdout=output, timeout=remaining).stdout

    last_error = None
    while time.monotonic() < deadline:
        # A process exit is a hard failure, even if the last frame is still on disk.
        if b"OKXNative" not in run("ps", "-p", str(pid), "-o", "comm=", output=subprocess.PIPE):
            raise RuntimeError(f"{name}: original app process {pid} exited")
        try:
            posture = json.loads(run("hinge", "--json", "posture", output=subprocess.PIPE))
            state = {"angle": posture["angle"], "active": posture["activeDisplay"],
                     "displays": posture["displays"], "ui": json.loads(frame.read_text())}
            panel = check_frame(pose, state, pid, previous, live=True)
            shot = json.loads(run("hinge", "--json", "screenshot", str(image), output=subprocess.PIPE))
            state["display"] = shot["display"]
            check_image(name, panel, state["display"], image)
            run(str(visible), str(image))
        except (ValueError, KeyError, FileNotFoundError, subprocess.CalledProcessError) as exc:
            if str(exc) != last_error:
                print(f"Waiting for {name}: {exc}", flush=True)
                last_error = str(exc)
            time.sleep(2)
            continue
        stem.with_suffix(".json").write_text(json.dumps(state, indent=2) + "\n")
        print(f"Captured {name}: {state['angle']}° {state['active']} frame={state['ui']['serial']}", flush=True)
        return state["ui"]["serial"]
    raise TimeoutError(f"{name}: no valid frame within {timeout}s. Last observation: {last_error}")


def capture(directory, pid, probe, visible):
    frame = probe / "frame.json"
    serial = 0
    for pose in POSES:
        name, angle, _ = pose
        if name == "04-trade-cover":
            (probe / "trade").touch()
        else:
            # -t controls angle confirmation only. Endpoint --wait has a fixed
            # 30s display timeout. Use our own panel and Slint checks instead.
            command = {0: ["close"], 180: ["open"], 90: ["--wait", "half"]}[angle]
            subprocess.run(["hinge", "-t", "60", *command], check=True, timeout=120)
        if frame.exists():
            serial = max(serial, json.loads(frame.read_text())["serial"])
        print(f"Waiting for {name} at {angle}° after frame {serial}", flush=True)
        serial = capture_frame(pose, directory / ("Duo-" + name), pid, serial, frame, visible)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("pid", type=int)
    parser.add_argument("--capture", nargs=2, metavar=("PROBE", "VISIBLE"), type=Path)
    args = parser.parse_args()
    if args.capture:
        capture(args.directory, args.pid, *args.capture)
    verify(args.directory, args.pid)
