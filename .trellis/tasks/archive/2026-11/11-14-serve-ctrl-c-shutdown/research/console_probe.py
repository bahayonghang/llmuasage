"""Read-only isolated-console Ctrl+C probe; all state stays next to this file."""
import ctypes
import json
import os
from pathlib import Path
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
kernel = ctypes.WinDLL("kernel32", use_last_error=True)
kernel.AttachConsole.argtypes = [ctypes.c_uint32]
kernel.GenerateConsoleCtrlEvent.argtypes = [ctypes.c_uint32, ctypes.c_uint32]
kernel.SetConsoleCtrlHandler.argtypes = [ctypes.c_void_p, ctypes.c_int]
HANDLER = ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_uint32)
ignore_controller_signal = HANDLER(lambda event: 1)

def run(label, binary, extra):
    home = HERE / ("state-" + label)
    home.mkdir(exist_ok=True)
    out = home / "stdout.txt"
    err = home / "stderr.txt"
    env = os.environ.copy()
    env.update(LLMUSAGE_HOME=str(home), LLMUSAGE_LOG="info")
    env.pop("SSH_CONNECTION", None)
    env.pop("SSH_TTY", None)
    si = subprocess.STARTUPINFO()
    si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    si.wShowWindow = 0
    with out.open("wb") as stdout, err.open("wb") as stderr:
        proc = subprocess.Popen([str(binary), "serve", "--port", "0", *extra], env=env,
            cwd=HERE, stdin=subprocess.DEVNULL,
            stdout=stdout, stderr=stderr, creationflags=subprocess.CREATE_NEW_CONSOLE,
            startupinfo=si)
        start = time.monotonic()
        ready = False
        while time.monotonic() - start < 15:
            if "Local dashboard:" in out.read_text(errors="replace"):
                ready = True
                break
            if proc.poll() is not None:
                break
            time.sleep(.05)
        time.sleep(.5)
        console_state = json.loads(subprocess.check_output([sys.executable,
            str(HERE / "inspect_console.py"), str(proc.pid)], text=True))
        kernel.FreeConsole()
        attached = bool(kernel.AttachConsole(proc.pid))
        attach_error = ctypes.get_last_error() if not attached else 0
        ignored = bool(kernel.SetConsoleCtrlHandler(ignore_controller_signal, True)) if attached else False
        signalled = bool(kernel.GenerateConsoleCtrlEvent(0, 0)) if attached else False
        signal_error = ctypes.get_last_error() if not signalled else 0
        # Stay attached until the OS dispatches the event, then detach this probe only.
        time.sleep(.25)
        kernel.FreeConsole()
        try:
            code = proc.wait(timeout=7)
            forced = False
        except subprocess.TimeoutExpired:
            forced = True
            proc.kill()
            code = proc.wait(timeout=3)
        result = dict(label=label, ready=ready, attached=attached,
            attach_error=attach_error, ignored=ignored, signalled=signalled,
            signal_error=signal_error, forced=forced, exit_code=code,
            console_state=console_state,
            stdout=out.read_text(errors="replace"), stderr=err.read_text(errors="replace"))
        print(json.dumps(result, ensure_ascii=False), flush=True)

if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve()
    if len(sys.argv) == 2:
        run("no-open", binary, ["--no-open"])
    else:
        run("default-open", binary, [])
