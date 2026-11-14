"""Prove launcher console inheritance in a private hidden console, without a browser."""
import ctypes
from ctypes import wintypes
import json
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
k = ctypes.WinDLL("kernel32", use_last_error=True)
k.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
k.CreateFileW.restype = wintypes.HANDLE
k.GetConsoleMode.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
k.SetConsoleMode.argtypes = [wintypes.HANDLE, wintypes.DWORD]
k.CloseHandle.argtypes = [wintypes.HANDLE]

def console():
    handle = k.CreateFileW("CONIN$", 0xC0000000, 3, None, 3, 0, None)
    mode = wintypes.DWORD()
    ok = bool(k.GetConsoleMode(handle, ctypes.byref(mode)))
    return handle, mode.value, ok

if "--mutate" in sys.argv:
    h, mode, ok = console()
    changed = bool(k.SetConsoleMode(h, mode & ~7)) if ok else False
    k.CloseHandle(h)
    Path(sys.argv[-1]).write_text(json.dumps(dict(attached=ok, changed=changed)))
elif "--host" in sys.argv:
    h, initial, ok = console()
    assert ok
    results = []
    for label, flags in [("inherited", 0), ("no-window", subprocess.CREATE_NO_WINDOW)]:
        k.SetConsoleMode(h, initial)
        marker = HERE / (label + "-mode.json")
        # Same synchronous cmd launch shape as BrowserLaunchPlan; the child
        # demonstrates any launcher or AutoRun's access to the shared CONIN$.
        line = subprocess.list2cmdline([sys.executable, str(Path(__file__)), "--mutate", str(marker)])
        subprocess.run('cmd /D /S /C "' + line + '"', creationflags=flags,
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            check=True)
        _, after, _ = console()
        results.append(dict(label=label, before=hex(initial), after=hex(after), child=json.loads(marker.read_text())))
    k.SetConsoleMode(h, initial)
    k.CloseHandle(h)
    print(json.dumps(results))
else:
    si = subprocess.STARTUPINFO()
    si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    si.wShowWindow = 0
    result = subprocess.run([sys.executable, str(Path(__file__)), "--host"],
        creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=si,
        stdin=subprocess.DEVNULL, capture_output=True, text=True)
    print(result.stdout.strip())
    if result.returncode:
        print(result.stderr)
        sys.exit(result.returncode)
