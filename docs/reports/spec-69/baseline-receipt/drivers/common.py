from contextlib import closing
from pathlib import Path
import datetime, hashlib, json, os, shutil, sqlite3, subprocess, sys, time, urllib.request

TOOLS = Path(__file__).resolve().parent
PACKAGE = TOOLS.parent
T = "2026-12-03T12:00:00Z"
THROUGH = T[:10]
def input_path(key):
    value = os.getenv("LLMUSAGE_BENCH_" + key)
    if not value:
        raise SystemExit("Set LLMUSAGE_BENCH_" + key + " to the external " + key.lower() + " path.")
    return Path(value).expanduser().resolve()
ROOT = input_path("OUTPUT")
ROOT.mkdir(parents=True, exist_ok=True)
FIXTURE = input_path("FIXTURE")
def fresh_workspace(name):
    if Path(name).name != name or name in ("", ".", ".."):
        raise SystemExit("Choose a single directory name for the run tag.")
    directory = ROOT / name
    directory.mkdir(exist_ok=False)
    return directory
FLAGS = subprocess.CREATE_NO_WINDOW
def now(): return datetime.datetime.now(datetime.UTC).isoformat()
def digest(p):
    with Path(p).open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()
def save(path,obj): Path(path).write_text(json.dumps(obj,indent=2,ensure_ascii=False)+"\n",encoding="utf8")
def isolate(suite):
    # Allowlist the minimum Windows runtime environment. No inherited provider variables or PATH.
    profile = ROOT / suite
    env = {k:os.environ[k] for k in ("SYSTEMROOT","WINDIR","COMSPEC","PATHEXT","PROGRAMFILES","PROGRAMFILES(X86)","PROGRAMW6432","SYSTEMDRIVE","PROCESSOR_ARCHITECTURE","NUMBER_OF_PROCESSORS") if k in os.environ}
    env['PATH'] = str(Path(os.environ["SYSTEMROOT"])/"System32")
    env['TZ'] = "UTC"
    testhome=profile/'user'
    for k in ("HOME","USERPROFILE"): env[k]=str(testhome)
    env["HOMEDRIVE"],env["HOMEPATH"]=testhome.drive,str(testhome)[len(testhome.drive):]
    for k,sub in {"LLMUSAGE_HOME":"runtime","APPDATA":"roaming","LOCALAPPDATA":"local","TEMP":"tmp","TMP":"tmp","XDG_CONFIG_HOME":"xdg-config","XDG_DATA_HOME":"xdg-data","XDG_CACHE_HOME":"xdg-cache","XDG_STATE_HOME":"xdg-state","WEBVIEW2_USER_DATA_FOLDER":"webview"}.items():
        d=profile/sub; d.mkdir(parents=True,exist_ok=True); env[k]=str(d)
    testhome.mkdir(exist_ok=True)
    if 'native' in suite:
        for k,sub in [('APPDATA','Roaming'),('LOCALAPPDATA','Local')]:
            path=testhome/'AppData'/sub
            path.mkdir(parents=True,exist_ok=True)
            env[k]=str(path)
    # Keep provider-specific variables unset: product fallback is the empty synthetic home.
    # Block unexpected HTTP(S) egress in Rust; allow requests to local fixtures.
    for k in ("HTTP_PROXY","HTTPS_PROXY","ALL_PROXY"): env[k]="http://127.0.0.1:9"
    env["NO_PROXY"]="localhost,127.0.0.1"
    return env
def backup(source,destination):
    with closing(sqlite3.connect(Path(source).resolve().as_uri()+'?mode=ro',uri=True)) as original, closing(sqlite3.connect(destination)) as dest:
        original.backup(dest)
def wait_url(url):
    for i in range(50):
        try:
            with urllib.request.urlopen(url,timeout=.15) as res: return res.read()
        except OSError: time.sleep(.05)
    raise RuntimeError('unavailable '+url)
def stop(proc):
    if proc and proc.poll() is None:
        proc.terminate()
        try: proc.wait(5)
        except subprocess.TimeoutExpired: proc.kill(); proc.wait(5)

