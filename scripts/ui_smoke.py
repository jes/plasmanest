#!/usr/bin/env python3
"""Drive the real portable executable through X11; no app-only test hooks."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from PIL import Image
from Xlib import X, display, protocol

ROOT = Path(__file__).resolve().parent.parent
BINARY = Path(os.environ.get("PLASMANEST_BINARY", ROOT / "dist/plasmanest"))
ARTIFACTS = ROOT / "dist" / "smoke"
ARTIFACTS.mkdir(parents=True, exist_ok=True)


def command(*args):
    return subprocess.check_output(["xdotool", *map(str, args)], text=True).strip()


with tempfile.TemporaryDirectory(prefix="plasmanest-ui-") as temporary:
    temporary = Path(temporary)
    source = temporary / "bracket.svg"
    shutil.copyfile(ROOT / "examples/bracket.svg", source)
    project = temporary / "job.plasmanest"
    output = temporary / "job.nc"
    log = open(ARTIFACTS / "stderr.log", "w+")
    process = subprocess.Popen([str(BINARY)], stderr=log, stdout=log)
    window = None

    def screenshot(name):
        d = display.Display()
        w = d.create_resource_object("window", int(window))
        g = w.get_geometry()
        raw = w.get_image(0, 0, g.width, g.height, X.ZPixmap, 0xFFFFFFFF)
        image = Image.frombytes("RGB", (g.width, g.height), raw.data, "raw", "BGRX")
        image.save(ARTIFACTS / name)
        d.close()
        return image

    def wait(condition, message, timeout=8):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if condition():
                return
            assert process.poll() is None, (message, (ARTIFACTS / "stderr.log").read_text())
            time.sleep(0.05)
        screenshot("failure.png")
        raise AssertionError(message)

    def click(x, y, button=1):
        command("mousemove", "--window", window, x, y, "click", button)
        time.sleep(0.2)

    def key(keys):
        command("key", "--clearmodifiers", keys)
        time.sleep(0.2)

    def enter_path(path):
        key("ctrl+a")
        command("type", "--clearmodifiers", "--delay", 1, str(path))
        key("Return")

    def saved_count(count):
        try:
            return len(json.loads(project.read_text())["instances"]) == count
        except (OSError, ValueError):
            return False

    try:
        window = command("search", "--sync", "--class", "Plasmanest").splitlines()[0]
        command("windowfocus", window)
        time.sleep(0.6)
        screenshot("01-blank.png")

        # Open dialog starts with the path input focused, including on desktops
        # without portals, zenity, kdialog or installed GUI libraries.
        key("ctrl+o")
        enter_path(source)
        wait(lambda: "*" in command("getwindowname", window), "Geometry was not imported")
        time.sleep(0.5)
        key("ctrl+s")
        enter_path(project)
        wait(lambda: saved_count(1), "Project was not saved")
        p = json.loads(project.read_text())
        assert any(v["bulge"] for c in p["definitions"][0]["contours"] for v in c["vertices"])

        click(100, 125)  # first imported file
        click(518, 16)   # copies toolbar
        screenshot("02-copy-dialog.png")
        click(500, 514)  # Add copies (linked by default)
        key("ctrl+s")
        wait(lambda: saved_count(2), "Linked copy was not created")
        p = json.loads(project.read_text())
        assert len(p["definitions"]) == 1
        assert p["instances"][0]["definition"] == p["instances"][1]["definition"]

        click(478, 16)   # shared mirror
        key("ctrl+s")
        wait(lambda: json.loads(project.read_text())["definitions"][0]["mirror"], "Mirror did not apply")

        click(518, 16)
        click(475, 492)  # independent radio
        click(500, 514)
        key("ctrl+s")
        wait(lambda: saved_count(3), "Independent copy was not created")
        p = json.loads(project.read_text())
        assert len(p["definitions"]) == 2
        independent_id = p["instances"][2]["definition"]
        click(478, 16)
        key("ctrl+s")
        p = json.loads(project.read_text())
        assert not p["definitions"][0]["mirror"]
        assert next(d for d in p["definitions"] if d["id"] == independent_id)["mirror"]

        # Saved projects can be replaced through the same Open action.
        # A smaller sheet makes canvas editing and toolpaths easier to inspect.
        p["width"], p["height"] = 240, 140
        project.write_text(json.dumps(p))
        key("ctrl+o")
        enter_path(project)
        time.sleep(0.6)
        screenshot("03-project-opened.png")

        click(660, 16)   # Nest settings
        click(580, 200)  # actual Nest action
        time.sleep(11)
        key("ctrl+s")
        wait(lambda: saved_count(3), "Nesting did not retain requested instances")
        p = json.loads(project.read_text())
        assert all(i["enabled"] for i in p["instances"]), p["instances"]
        assert len({(round(i["position"]["x"], 3), round(i["position"]["y"], 3)) for i in p["instances"]}) == 3
        subprocess.run([str(BINARY), "--check", str(project)], check=True)
        screenshot("04-arranged.png")

        click(825, 16)   # Post-process validates and then opens Save G-code
        time.sleep(1)
        screenshot("05-gcode-save.png")
        enter_path(output)
        wait(output.exists, "G-code was not written")
        code = output.read_text()
        assert "G2 X" in code and "G3 X" in code and "M3 S" in code and "G4 P" in code
        assert "(Cut 1:" in code and code.endswith("M2 (End of job)\n")

        # A clean New action returns to an empty project; it must not import a
        # project as geometry or confuse G-code export with project saving.
        key("ctrl+n")
        wait(lambda: command("getwindowname", window).startswith("Untitled"), "New project shortcut failed")
        key("ctrl+o")
        enter_path(project)
        wait(lambda: command("getwindowname", window).startswith("job.plasmanest"), "Saved project did not reopen")

        click(100, 125)
        click(478, 16)
        wait(lambda: "*" in command("getwindowname", window), "Edit did not mark project unsaved")
        key("ctrl+n")
        screenshot("06-unsaved-confirmation.png")
        key("Escape")
        assert command("getwindowname", window).startswith("job.plasmanest")
        assert "*" in command("getwindowname", window), "Cancel lost the unsaved project"
        key("ctrl+s")
        wait(lambda: "*" not in command("getwindowname", window), "Project did not save after cancelling replacement")

        # Normal window-manager close must terminate cleanly.
        d = display.Display()
        w = d.create_resource_object("window", int(window))
        protocols = d.intern_atom("WM_PROTOCOLS")
        delete = d.intern_atom("WM_DELETE_WINDOW")
        w.send_event(protocol.event.ClientMessage(window=w, client_type=protocols, data=(32, [delete, 0, 0, 0, 0])), event_mask=0)
        d.flush()
        process.wait(timeout=5)
        d.close()
        assert process.returncode == 0, (ARTIFACTS / "stderr.log").read_text()
        print("GUI smoke passed: import, save/open, linked/independent copies, transforms, nesting, DRC, arc G-code export, unsaved confirmation and close")
    except Exception:
        if window and process.poll() is None:
            screenshot("failure.png")
        raise
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
        log.close()
