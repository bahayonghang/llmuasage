"""在私有 Windows 桌面回归 Debug 首屏和重复无障碍节点；只使用临时合成库。

cargo +1.100.1 build --locked --manifest-path desktop/native/Cargo.toml
python -B scripts/spec-77/debug_window.py --out desktop/native/target/debug-window-01
依赖同 first_window.py：pywin32、psutil、Pillow。
"""
import argparse
import json
import os
import sqlite3
import subprocess
import sys
from contextlib import closing, contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

import win32con as wc
import win32gui as gui
from first_window import USER, check_exe, require
from scope_window import ScopeWindow, assert_private, private_desktop


@contextmanager
def launch(exe, env, out, name):
    # 显式重定向 GUI 子系统的 stderr，保留 panic 原因而不只报告退出码。
    with (out / f'{name}.log').open('wb') as log:
        process = subprocess.Popen([str(exe)], env=env, stdout=log, stderr=log)
        try:
            yield process.pid
            code = process.wait(timeout=10)
            require(code == 0, f'{name}: exit 0x{code & 0xffffffff:08x}')
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=10)
            log.write(f'\n{name}: exit 0x{process.returncode & 0xffffffff:08x}\n'.encode())


def exercise(args, root, receipt):
    env = dict(os.environ)
    home = root / 'profile'
    home.mkdir()
    # 不读取用户的数据库、偏好或任何来源凭据，不执行同步。
    env.update(LLMUSAGE_HOME=str(home), USERPROFILE=str(root), HOME=str(root),
               RUST_BACKTRACE='1')
    for key in ('CODEX_HOME', 'CLAUDE_CONFIG_DIR', 'OPENCODE_CONFIG_DIR'):
        path = root / key
        path.mkdir()
        env[key] = str(path)
    prefs = home / 'desktop.json'
    profile = {'locale': 'en', 'theme': 'dark', 'range_preset': 'all',
               'window': 'all', 'auto_refresh_ms': 0, 'filter': {'timezone': 'UTC'}}
    prefs.write_text(json.dumps(profile), encoding='utf8')
    with launch(args.exe, env, args.out, 'empty') as pid:
        win = ScopeWindow(pid, env, args.out, receipt)
        win.see('Empty database renders', 'No usage recorded yet. Choose Refresh after syncing.')
        win.close()
    with closing(sqlite3.connect(home / 'llmusage.db')) as db, db:
        # 第六个来源生成“其余来源”，不能与模型排行的第一行共用节点。
        sources = ['codex', *(f'historical-{suffix}' for suffix in 'abcde')]
        for i, source in enumerate(sources):
            db.execute('''INSERT INTO usage_event
                (event_key, source, model, host_id, project_hash, event_at, hour_start,
                 input_tokens, output_tokens, total_tokens, session_id, created_at,
                 cache_read_tokens, cache_creation_tokens, reasoning_output_tokens)
                VALUES (?, ?, 'test-model', 'test-host', 'test-project',
                 '2026-03-01T00:00:00Z', '2026-03-01T00:00:00Z', 60, 30, 90, ?, '', 0, 0, 0)''',
                       (f'test-{i}', source, f'session-{i}'))
    for locale, theme in [('en', 'dark'), ('zh', 'light')]:
        profile.update(locale=locale, theme=theme)
        prefs.write_text(json.dumps(profile), encoding='utf8')
        with launch(args.exe, env, args.out, locale) as pid:
            win = ScopeWindow(pid, env, args.out, receipt)
            win.resize(1280)
            win.see('Populated summary', '540')
            win.scroll(-20)
            zh = locale == 'zh'
            win.see('Both ranking headings and historical rows survive',
                    '来源' if zh else 'Sources', '模型' if zh else 'Models',
                    'historical-a', 'historical-b', '其余来源' if zh else 'Other sources',
                    '筛选模型 · test-model' if zh else 'Filter model · test-model')
            win.capture(1280, theme, 'rankings')
            win.scroll(30)
            win.click('筛选' if zh else 'Filters')
            win.see('All dimension labels survive', *(['来源', '模型', '主机', '项目'] if zh else
                                                      ['Source', 'Model', 'Host', 'Project']))
            win.press(wc.VK_ESCAPE)
            win.see('Dismiss editor', '540')
            win.close()
        profile['filter'].update(model='test-model', host_id='test-host', project_hash='test-project')
        prefs.write_text(json.dumps(profile), encoding='utf8')
        with launch(args.exe, env, args.out, locale + '-filtered') as pid:
            win = ScopeWindow(pid, env, args.out, receipt)
            win.see('Every applied dimension survives', '540',
                    ('模型' if zh else 'Model') + ' · test-model',
                    ('主机' if zh else 'Host') + ' · test-host',
                    ('项目' if zh else 'Project') + ' · test-project')
            win.close()
        profile['filter'] = {'timezone': 'UTC'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=lambda p: Path(p).resolve(),
                        default=Path('desktop/native/target/debug/llmusage-native.exe').resolve())
    parser.add_argument('--out', type=lambda p: Path(p).resolve(), required=True)
    parser.add_argument('--desktop', help=argparse.SUPPRESS)
    args = parser.parse_args()
    if not args.desktop:
        require(not args.out.exists(), 'Choose a new output directory')
        status = private_desktop()
        result = args.out / 'receipt.json'
        try:
            receipt = json.loads(result.read_text(encoding='utf8'))
        except (OSError, ValueError) as error:
            sys.exit(f'Cannot read {result}: {error} (desktop exit {status})')
        if status or not receipt['passed']:
            sys.exit(f"{receipt.get('error')} (desktop exit {status}); see {args.out}")
        print(f"Passed: {len(receipt['launches'])} launches, {len(receipt['steps'])} UIA checks")
        return 0
    assert_private(args.desktop)
    check_exe(args.exe)
    require(USER.SetThreadDpiAwarenessContext(-4), 'No per-monitor DPI support')
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {'passed': False, 'launches': [], 'steps': [], 'images': []}
    try:
        with TemporaryDirectory(prefix='llmusage-debug-') as root:
            anchor = gui.CreateWindow('STATIC', '', 0, 0, 0, 1, 1, 0, 0, 0, None)
            try:
                exercise(args, Path(root), receipt)
            finally:
                gui.DestroyWindow(anchor)
        receipt['passed'] = True
    except Exception as error:
        receipt['error'] = str(error)
        raise
    finally:
        (args.out / 'receipt.json').write_text(json.dumps(receipt, ensure_ascii=False, indent=2),
                                               encoding='utf8')
    return 0


if __name__ == '__main__':
    sys.exit(main())
