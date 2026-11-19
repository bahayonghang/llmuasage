"""Portable overview smoke test. Seed a disposable database, then drive the real web UI."""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import runpy
import socket
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
import time
from urllib.error import URLError
from urllib.parse import parse_qs, urlparse
from urllib.request import urlopen

from playwright.sync_api import expect, sync_playwright


@contextmanager
def serve(binary, home, user):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    base = f'http://127.0.0.1:{port}'
    env = dict(os.environ, HOME=str(user), USERPROFILE=str(user), PATH=str(user/'bin'),
               XDG_CONFIG_HOME=str(user/'config'), XDG_DATA_HOME=str(user/'data'),
               APPDATA=str(user/'appdata'), LOCALAPPDATA=str(user/'localappdata'))
    for key in ('CODEX_HOME','KIMI_CODE_HOME','OPENCODE_HOME','PI_AGENT_DIR','ANTIGRAVITY_HOME',
                'AGY_HOME','GROK_HOME','ZCODE_HOME','DSH_HOME','GEMINI_CLI_HOME'):
        env.pop(key,None)
    proc = subprocess.Popen([binary, '--home', home, 'serve', '--no-open', '--port', str(port)],
                            env=env, stdout=subprocess.DEVNULL,
                            creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
    try:
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and proc.poll() is None:
            try:
                with urlopen(base+'/api/health', timeout=1) as response:
                    if response.status == 200: break
            except (OSError, URLError):
                time.sleep(.1)
        else:
            raise RuntimeError('Isolated serve did not start')
        yield base
    finally:
        if proc.poll() is None: proc.terminate()
        proc.wait(timeout=10)


def ready(page):
    page.evaluate("async () => window.qaState = (await import('/assets/runtime.js')).getRuntimeState")
    page.wait_for_function("() => qaState()?.loadState?.phase === 'complete' && !qaState().secondaryRefreshing")


def check(page, base):
    day = 'since=2026-11-19&until=2026-11-19&timezone=America%2FNew_York'
    page.goto(f'{base}/?{day}&model=zero')
    ready(page)
    current = page.locator('.agent-badge[data-evidence=current]')
    expect(current).to_have_count(1)
    expect(current).to_have_attribute('data-source','codex')
    expect(page.locator('.agent-badge[data-source=opencode]')).to_have_attribute('data-evidence','installed')
    expect(page.locator('.agent-badge[data-source=kimi_code]')).to_have_attribute('data-evidence','detected')
    expect(page.locator('.agent-badge[data-source=pi]')).to_have_attribute('data-evidence','history')
    expect(page.locator('#status-panel')).to_contain_text('2026-11-17 11:00')
    expect(page.locator('#status-panel')).to_contain_text('同步失败 2026-11-18 11:00')
    expect(page.locator('#hour-of-week')).to_contain_text('Token 用量为 0')
    expect(page.locator('#summary-cards')).not_to_contain_text('antigravity')
    page.goto(f'{base}/?{day}&source=claude&model=older')
    ready(page)
    notice = page.locator('#overview-notice')
    expect(notice).to_contain_text('2026-11-19')
    expect(notice).not_to_contain_text('2026-10-12')
    notice.get_by_role('button').click()
    page.wait_for_url('**/*range=all*')
    ready(page)
    params = parse_qs(urlparse(page.url).query)
    assert params['source'] == ['claude'] and params['model'] == ['older']
    assert params['timezone'] == ['America/New_York'] and 'since' not in params and 'until' not in params
    expect(page.locator('#summary-cards .summary-card')).to_have_count(6)
    expect(page.locator('#trends-daily svg')).not_to_have_count(0)
    page.route('**/api/trends_daily?**', lambda route: route.fulfill(status=504), times=1)
    page.goto(f'{base}/?range=all')
    ready(page)
    expect(page.locator('#trends-daily')).to_contain_text('超时')
    expect(page.locator('#summary-cards .summary-card')).to_have_count(6)
    requests = []
    page.on('request', lambda req: requests.append(urlparse(req.url).path))
    page.locator('#trends-daily [data-retry-section]').click()
    expect(page.locator('#trends-daily svg')).not_to_have_count(0)
    assert [path for path in requests if path.startswith('/api/')] == ['/api/trends_daily']

    page.route('**/api/hour_of_week?**', lambda route: route.fulfill(status=403), times=1)
    page.goto(f'{base}/?range=all&timezone=UTC%2B8')
    ready(page)
    expect(page.locator('#status-panel')).to_contain_text('2026-11-18 00:00')
    expect(page.locator('#hour-of-week')).to_contain_text('没有权限')
    page.locator('#hour-of-week [data-retry-section]').click()
    expect(page.locator('#hour-of-week .hm-cell')).to_have_count(168)

    page.evaluate("""() => { qaState().activeJobSnapshot = {
        status: 'cancelled', started_at: '2026-11-10T11:00:00Z', finished_at: '2026-11-10T12:00:00Z'
    }; }""")
    page.locator('[data-range-preset="7d"]').click()
    ready(page)
    expect(page.locator('#status-panel')).to_contain_text('同步失败')

    # Keep the new empty range's summary pending while its core is already on screen.
    pending = []
    def hold_summary(route):
        pending.append(route)
        page.evaluate("window.qaSummaryHeld = true")

    page.route('**/api/home_overview?**', hold_summary, times=1)
    page.locator('#filter-model').fill('no-such-model')
    page.locator('#filters-apply').click()
    expect(page.locator('#overview-notice')).to_be_visible()
    expect(page.locator('#summary-cards .summary-card')).to_have_count(0)
    page.wait_for_function("window.qaSummaryHeld === true", timeout=10000)
    pending[0].continue_()
    ready(page)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', type=Path, default=Path('target/debug/llmusage.exe'))
    parser.add_argument('--fixture', type=Path, default=Path(__file__).resolve().parents[2] /
                        '11-19-serve-overview-a-baseline/research/fixture.py')
    parser.add_argument('--chrome', default=r'C:\Program Files\Google\Chrome\Application\chrome.exe')
    args = parser.parse_args()
    binary = args.binary.resolve()
    with TemporaryDirectory(prefix='llmusage-overview-test-') as tmp:
        home, user = Path(tmp)/'home', Path(tmp)/'user'
        (user/'.kimi-code/sessions').mkdir(parents=True)
        (user/'bin').mkdir()
        (user/'bin/opencode.cmd').write_text('@exit /b 0',encoding='ascii')
        home.mkdir()
        with serve(binary,home,user): pass
        db = home/'llmusage.db'
        runpy.run_path(str(args.fixture))['seed'](db)
        with sqlite3.connect(db) as con:
            con.executemany('INSERT INTO run_log(command,status,started_at,finished_at,duration_ms) VALUES(?,?,?,?,?)', [
                ('sync','success','2026-11-17T15:59:59Z','2026-11-17T16:00:00Z',1000),
                ('sync','failed','2026-11-18T15:59:59Z','2026-11-18T16:00:00Z',1000)])
        con.close()
        with serve(binary,home,user) as base, sync_playwright() as pw:
            with pw.chromium.launch(executable_path=args.chrome,headless=True) as browser:
                check(browser.new_page(timezone_id='America/New_York',color_scheme='dark'),base)
    print('Source, timestamps, zero tokens, recovery and local retry passed.')


if __name__ == '__main__':
    main()
