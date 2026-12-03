import ctypes, uuid, subprocess
from ctypes import wintypes
if __name__=='__main__':
    import sys
    if '--child' not in sys.argv:
        from common import isolate
        sys.exit(subprocess.call([sys.executable,__file__,'--child'],env=isolate('probe')))
    for key in ['3eb685db-65f9-4cf6-a03a-e3ef65729f3d','f1b32785-6fba-4fcf-9d55-7b8e7f157091','5E6C858F-0E22-4760-9AFE-EA3317B67173']:
        path=ctypes.c_wchar_p()
        rc=ctypes.windll.shell32.SHGetKnownFolderPath(uuid.UUID(key).bytes_le,0,None,ctypes.byref(path))
        print(key, rc, path.value)

