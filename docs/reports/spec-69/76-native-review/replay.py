"""Re-run the native review and the original #76 receipts. Use fresh external output directories."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

p=argparse.ArgumentParser(description=__doc__)
p.add_argument("stage",choices=("functional","timed"))
for opt in ("repo","package","output","host","dist","cli"):
    p.add_argument("--"+opt,type=Path,required=True)
p.add_argument("--commit",required=True)
for opt in ("database","oracle","web-all","web-gpt5","old-db","old-host","old-dist","new-db"):
    p.add_argument("--"+opt,type=Path)
a=p.parse_args()
if a.output.exists():
    p.error("choose a new external output directory")
if a.output.resolve().is_relative_to(a.repo.resolve()):
    p.error("place the output outside this checkout")
a.output.mkdir(parents=True)
def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source,"sha256").hexdigest()
identity={"commit":a.commit,"stage":a.stage,"candidate_cli_sha256":digest(a.cli),"candidate_host_sha256":digest(a.host),"candidate_dist":{file.relative_to(a.dist).as_posix():digest(file) for file in sorted(a.dist.rglob("*")) if file.is_file()}}
(a.output/"inputs.json").write_text(json.dumps(identity,indent=2)+"\n",encoding="utf8")
drivers=a.repo/"docs/reports/spec-69/76-native-drivers"
def run(driver,*args):
    subprocess.run([sys.executable,"-B",str(driver),*map(str,args)],check=True)
common=["--package",a.package,"--host",a.host,"--dist",a.dist]

if a.stage=="functional":
    if not all((a.database,a.oracle,a.web_all,a.web_gpt5)):
        p.error("functional needs --database, --oracle and both --web-all/--web-gpt5")
    raw=a.output/"review"
    rerun=a.output/"rerun"
    run(Path(__file__).with_name("native_review.py"),"--repo",a.repo,*common,"--commit",a.commit,
        "--database",a.database,"--oracle",a.oracle,"--web-all",a.web_all,"--web-gpt5",a.web_gpt5,"--output",raw)
    for name in ("interaction.py","cache_check.py","oracle_check.py"):
        run(drivers/name,"interaction",*common,"--database",a.database,"--oracle",a.oracle,"--output",rerun)
else:
    if not all((a.old_db,a.old_host,a.old_dist,a.new_db)):
        p.error("timed needs --old-db, --old-host, --old-dist and --new-db")
    run(drivers/"cold.py","--package",a.package,"--output",a.output,"--old-db",a.old_db,"--old-host",a.old_host,
        "--old-dist",a.old_dist,"--new-db",a.new_db,"--new-host",a.host,"--new-dist",a.dist)
    run(drivers/"measure.py","baseline","--package",a.package,"--output",a.output,
        "--database",a.old_db,"--host",a.old_host,"--dist",a.old_dist)
    run(drivers/"measure.py","candidate",*common,"--output",a.output,"--database",a.new_db)
