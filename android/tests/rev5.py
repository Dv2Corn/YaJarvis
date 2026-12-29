"""Host tests for the foreground launcher. No ADB, audio devices or Internet."""
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest


class Preview(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.env = dict(PATH=f"{self.root}:/usr/bin:/bin", USER_ID="2000", PYTHON=sys.executable,
                        MODEL="yandexstation_2", REV="5", SDK="28", ABI="arm64-v8a", AAUDIO="yes")
        shutil.copy(Path(__file__).resolve().parents[1] / "max-rev5.sh", self.root)
        self.stub("id", 'echo "$USER_ID"')
        self.stub("getprop", """case "$1" in
            ro.product.model) echo "$MODEL";;
            ro.boot.hardware.revision) echo "$REV";;
            ro.build.version.sdk) echo "$SDK";;
            ro.product.cpu.abi) echo "$ABI";;
            *) exit 2;;
        esac""")
        self.stub("aaudio-sink", 'test "$#" = 0 && ! read -r line && test "$AAUDIO" = yes')
        self.stub("mini1-pcm", "exit 1")
        self.stub("vqe-bridge", """if [ "$1" = --help ]; then exit 0; fi
echo "$$ $*" > bridge.started
exec sleep 20""")
        self.stub("jarvisd", """if [ "$1" = --version ]; then echo 0.11.9; exit 0; fi
test "$JARVIS_NO_AUTOUPDATE:$JARVIS_NO_COUNTER" = 1:1
echo "$$ $*" > core.started
mic=""
while [ "$#" -gt 0 ]; do
    if [ "$1" = -mic ] && [ "$#" -gt 1 ]; then mic="$2"; shift 2; else shift; fi
done
exec "$PYTHON" -I - "$mic" <<'PY'
import socket, sys, time
mic = sys.argv[1]
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
if mic.startswith("@"):
    s.bind("\\0" + mic[1:])
else:
    s.bind(mic)
open("mic.ready", "w").close()
time.sleep(20)
PY""")

    def stub(self, name, script):
        p = self.root / name
        p.write_text("#!/bin/sh\nset -eu\n" + script + "\n")
        p.chmod(0o700)

    def invoke(self, *args, **changes):
        return subprocess.run(["sh", "max-rev5.sh", *args], env=dict(self.env, **changes),
                              cwd=self.root, capture_output=True, timeout=4)

    def test_check_is_default_and_never_opens_audio(self):
        self.assertEqual(self.invoke().returncode, 0)
        self.assertFalse((self.root / ".max-run").exists())
        self.assertFalse((self.root / "settings.json").exists())
        self.assertFalse(list(self.root.glob("*.started")))

    def test_refuse_wrong_target_before_launch(self):
        for key, value in (("MODEL", "other"), ("REV", "1"), ("SDK", "26"),
                           ("ABI", "armeabi-v7a"), ("USER_ID", "0"), ("AAUDIO", "no")):
            with self.subTest(key=key):
                self.assertNotEqual(self.invoke("--voice", **{key: value}).returncode, 0)
        self.assertNotEqual(self.invoke("--unknown").returncode, 0)
        (self.root / "mini1-pcm").chmod(0o600)
        self.assertNotEqual(self.invoke("--voice").returncode, 0)
        self.assertFalse(list(self.root.glob("*.started")))

    def test_reject_legacy_or_busy_directory(self):
        flag = self.root / "no-alice"
        flag.touch()
        self.assertNotEqual(self.invoke("--voice").returncode, 0)
        flag.unlink()
        (self.root / ".max-run").mkdir()
        self.assertNotEqual(self.invoke("--voice").returncode, 0)
        self.assertFalse(list(self.root.glob("*.started")))

    def launch(self, mode, **extra_env):
        sock_name = f"@yj-test-{os.getpid()}/mic.sock" if Path("/proc/net/unix").is_file() else ""
        env = dict(self.env, **extra_env)
        if sock_name:
            env["JARVIS_MIC_SOCK"] = sock_name
        (self.root / "mic.ready").unlink(missing_ok=True)
        (self.root / "bridge.started").unlink(missing_ok=True)
        proc = subprocess.Popen(["sh", "max-rev5.sh", mode], env=env, cwd=self.root,
                                stdout=subprocess.DEVNULL, start_new_session=True)
        try:
            for _ in range(80):
                if proc.poll() is not None:
                    self.fail("launcher stopped unexpectedly")
                if (self.root / "mic.ready").exists() and (
                    mode == "--panel" or (self.root / "bridge.started").exists()
                ):
                    break
                time.sleep(0.05)
            else:
                self.fail("launcher timed out")
            self.assertIn("-listen 127.0.0.1:8081", (self.root / "core.started").read_text())
            self.assertTrue((self.root / "settings.json").is_file())
            self.assertEqual((self.root / "bridge.started").exists(), mode == "--voice")
            proc.terminate()
            self.assertEqual(proc.wait(timeout=4), 130)
            self.assertFalse((self.root / ".max-run").exists())
            for f in self.root.glob("*.started"):
                with self.assertRaises(ProcessLookupError):
                    os.kill(int(f.read_text().split()[0]), 0)
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()

    def test_panel_only(self):
        (self.root / "settings.json").write_text('{"custom":true}\n')
        self.launch("--panel")
        self.assertEqual((self.root / "settings.json").read_text(), '{"custom":true}\n')

    def test_voice_and_stop(self):
        self.launch("--panel")
        self.launch("--voice")

    def test_optional_bio_daemon_lifecycle(self):
        self.stub("jarvis-bio", 'test "$1" = --daemon\necho "$$ $*" > bio.started\nexec sleep 20')
        (self.root / "speaker_bio.onnx").write_bytes(b"onnx")
        self.launch("--voice")
        self.assertTrue((self.root / "bio.started").is_file())


if __name__ == "__main__":
    unittest.main()
