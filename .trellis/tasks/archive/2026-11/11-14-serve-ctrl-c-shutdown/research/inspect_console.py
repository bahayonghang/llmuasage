"""Read-only console mode and process state probe; never generates input or signals."""
import ctypes
from ctypes import wintypes
import json
import sys

k = ctypes.WinDLL("kernel32", use_last_error=True)
k.AttachConsole.argtypes = [wintypes.DWORD]
k.CreateFileW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
k.CreateFileW.restype = wintypes.HANDLE
k.GetConsoleMode.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
k.CloseHandle.argtypes = [wintypes.HANDLE]
k.FreeConsole()
attached = bool(k.AttachConsole(int(sys.argv[1])))
result = dict(attached=attached, attach_error=ctypes.get_last_error() if not attached else 0)
if attached:
    h = k.CreateFileW("CONIN$", 0x80000000, 3, None, 3, 0, None)
    mode = wintypes.DWORD()
    ok = bool(k.GetConsoleMode(h, ctypes.byref(mode)))
    result.update(console_mode_ok=ok, mode=hex(mode.value), processed_input=bool(mode.value & 1), line_input=bool(mode.value & 2), echo_input=bool(mode.value & 4))
    k.CloseHandle(h)
    k.FreeConsole()
print(json.dumps(result))
