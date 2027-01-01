"""Read the UI Automation texts that the managed .NET client cannot see.

UIAutomationClient in Windows PowerShell predates FullDescription, which is where
AccessKit puts a description. Screen readers use the COM client, so ask that one.
"""
import ctypes
from ctypes import wintypes
from uuid import UUID

import pythoncom

from shell_window import require

NAMES = dict(name=30005, help=30013, description=30159)
AUTOMATION_ID = 30011
SUBTREE = 4
AUTOMATION = UUID("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee")
CLIENT = UUID("ff48dba4-60ef-4201-aa87-54103eef594e")


class Variant(ctypes.Structure):
    _fields_ = [("kind", ctypes.c_ushort), ("reserved", ctypes.c_ushort * 3),
                ("text", ctypes.c_void_p), ("rest", ctypes.c_void_p)]


def method(this, index, *types):
    """One COM method by its place in the interface. Failures raise OSError."""
    table = ctypes.cast(this, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
    call = ctypes.WINFUNCTYPE(ctypes.HRESULT, ctypes.c_void_p, *types)(table[index])
    return lambda *args: call(this, *args)


def release(this):
    table = ctypes.cast(this, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
    ctypes.WINFUNCTYPE(ctypes.c_ulong, ctypes.c_void_p)(table[2])(this)


def texts(hwnd, automation_id):
    """Name, HelpText and FullDescription of the one control with this ID."""
    pythoncom.CoInitialize()
    ole, strings = ctypes.OleDLL("ole32"), ctypes.WinDLL("oleaut32")
    strings.SysAllocString.restype = ctypes.c_void_p
    strings.SysFreeString.argtypes = [ctypes.c_void_p]
    pointer, out = ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)
    owned = []

    def obtain(call, *args):
        found = pointer()
        call(*args, ctypes.byref(found))
        require(found.value, f"No {automation_id} in the UI Automation tree")
        owned.append(found)
        return found

    wanted = Variant(kind=8, text=strings.SysAllocString(automation_id))
    try:
        client = obtain(ole.CoCreateInstance, CLIENT.bytes_le, None, 1, AUTOMATION.bytes_le)
        window = obtain(method(client, 6, wintypes.HWND, out), hwnd)
        condition = obtain(method(client, 23, ctypes.c_int, Variant, out), AUTOMATION_ID, wanted)
        control = obtain(method(window, 5, ctypes.c_int, pointer, out), SUBTREE, condition)
        result = {}
        for key, number in NAMES.items():
            value = Variant()
            method(control, 10, ctypes.c_int, ctypes.POINTER(Variant))(number, ctypes.byref(value))
            result[key] = ctypes.wstring_at(value.text) if value.kind == 8 and value.text else ""
            strings.SysFreeString(value.text if value.kind == 8 else None)
        return result
    finally:
        strings.SysFreeString(wanted.text)
        for item in reversed(owned):
            release(item)
