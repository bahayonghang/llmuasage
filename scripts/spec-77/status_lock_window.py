"""Verify that cancelling a waiting desktop never stops another Release CLI.

Set SPEC77_CLI to the absolute llmusage.exe path. All data lives in the
same private throwaway home as the native process, not in the user's profile.
"""
from contextlib import closing
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess

import win32con as wc

from first_window import launch, require, until
from scope_window import ScopeWindow, main
from status_window import checkpoint, shard


def contention(args, env, db, receipt):
    cli = Path(os.environ['SPEC77_CLI'])
    require(cli.is_absolute() and cli.name.lower() == 'llmusage.exe', 'Expected a Release CLI')
    with cli.open('rb') as stream:
        receipt['cli_sha256'] = hashlib.file_digest(stream, 'sha256').hexdigest()
    db.unlink()
    env['LLMUSAGE_PRICING_REFRESH'] = 'off'
    (db.parent / 'desktop.json').write_text(json.dumps({'range_preset': 'all', 'auto_refresh_ms': 0,
                  'filter': {'timezone': 'UTC', 'source': 'codex'}}), encoding='utf8')
    count = 5600
    day = datetime(2026, 1, 1, tzinfo=timezone.utc)
    for i in range(count):
        shard(env, i, day + timedelta(seconds=i))
    with launch(args.exe, env) as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.resize(1280)
        win.see('Fresh profile', '运行状态', '同步')
        win.click('运行状态')
        nodes = win.see('Initially idle', '立即同步', '工作锁可用')
        with subprocess.Popen([cli, 'sync', '--source', 'codex', '--json-events'], env=env,
                              cwd=db.parent, creationflags=subprocess.CREATE_NO_WINDOW,
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                              stderr=subprocess.DEVNULL) as worker:
            with closing(sqlite3.connect(db.as_uri() + '?mode=ro', uri=True)) as con:
                until('CLI did not commit a shard', lambda: con.execute('SELECT 1 FROM usage_event LIMIT 1').fetchone())
            win.click('立即同步', nodes)
            owner = f'cli · PID {worker.pid}'
            win.see('Waiting on external CLI', '取消同步', '取消', contains=['工作锁已占用，正在等待', owner])
            win.capture(1280, 'dark', 'waiting')
            win.press(wc.VK_RETURN)
            win.see('Enter cancels only the desktop job', '继续同步', '立即同步', contains=['同步已取消', owner])
            require(worker.poll() is None, 'CLI terminated before cancellation check')
            require(0 < checkpoint(db, receipt, 'waiting cancelled', False) < count, 'Expected live CLI import')
            require(worker.wait(timeout=100) == 0, 'External CLI failed')
        require(checkpoint(db, receipt, 'CLI completed') == count, 'CLI did not finish')
        win.click('刷新')
        win.see('Released lease and fresh totals', '工作锁可用', contains=[f'已存 {count}'])
        win.close()


if __name__ == '__main__':
    raise SystemExit(main(contention, __doc__))
