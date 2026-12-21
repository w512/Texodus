"""Sample macOS physical footprint after closing each large document in GPUI."""
import ctypes
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

base = Path(__file__).resolve().parents[1]
cycles = int(os.environ.get("TEXODUS_SMOKE_STRESS", "80"))
assert cycles > 0
subprocess.run(["cargo", "build", "--release", "--locked", "-p", "texodus-native",
                "--features", "smoke"], cwd=base, check=True)


class Usage(ctypes.Structure):
    # rusage_info_v0, sys/resource.h
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [
        (field, ctypes.c_uint64) for field in
        ("user", "system", "idle", "interrupts", "pageins", "wired", "resident",
         "footprint", "start", "exit")]


usage = Usage()
sample = ctypes.CDLL(None, use_errno=True).proc_pid_rusage
with tempfile.TemporaryDirectory(prefix="texodus-stress-") as directory:
    tmp = Path(directory).resolve()
    (tmp / "target").mkdir()
    (tmp / "fixtures").symlink_to(base / "fixtures", target_is_directory=True)
    env = dict(os.environ, TMPDIR=str(tmp), TEXODUS_SMOKE_STRESS=str(cycles))
    with subprocess.Popen([base / "target/release/texodus-native", "--smoke"], cwd=tmp,
                          env=env, stderr=subprocess.PIPE, text=True) as child:
        print("cycle,loaded_rss_kib,closed_rss_kib,closed_footprint_kib", flush=True)
        count = 0
        complete = False
        for line in child.stderr:
            if re.fullmatch(r"\d+,\d+,\d+", line.strip()):
                count += 1
                assert int(line.split(",")[0]) == count
                if sample(child.pid, 0, ctypes.byref(usage)):
                    raise OSError(ctypes.get_errno(), "proc_pid_rusage")
                print(line.strip(), usage.footprint // 1024, sep=",", flush=True)
            else:
                print(line, end="", file=sys.stderr)
                complete |= line.strip() == "Stress OK"
        assert child.wait(timeout=15) == 0 and complete and count == cycles
