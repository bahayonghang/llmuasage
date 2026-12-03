import ctypes
from ctypes import wintypes
def window_info(pid):
    u=ctypes.windll.user32
    u.SetThreadDpiAwarenessContext(ctypes.c_void_p(-4))
    windows=[]
    @ctypes.WINFUNCTYPE(wintypes.BOOL,wintypes.HWND,wintypes.LPARAM)
    def callback(hwnd,extra):
        owner=wintypes.DWORD()
        u.GetWindowThreadProcessId(hwnd,ctypes.byref(owner))
        if owner.value!=pid or not u.IsWindowVisible(hwnd): return True
        length=u.GetWindowTextLengthW(hwnd)
        buf=ctypes.create_unicode_buffer(length+1)
        u.GetWindowTextW(hwnd,buf,length+1)
        rect=wintypes.RECT()
        if u.GetClientRect(hwnd,ctypes.byref(rect)):
            windows.append({'hwnd':int(hwnd),'title':buf.value,'client_px':[rect.right,rect.bottom],'dpi':u.GetDpiForWindow(hwnd)})
        return True
    u.EnumWindows(callback,0)
    return windows

