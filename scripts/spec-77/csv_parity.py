"""#92: compare real loopback Web downloads with #76 Windows Save As files.

Windows, Python 3.11+, first_window dependencies, Playwright and installed Edge.
Supply --exe (sealed Release llmusage.exe), --db (#78 edge) and --out (new,
external directory). English downloads are full.csv and model.csv; Chinese
counterparts are under zh/. No installed desktop or personal browser session.
"""

import argparse
import csv
import hashlib
import io
import json
import os
import runpy
from datetime import UTC, datetime
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import parse_qs, urlsplit

from playwright.sync_api import expect, sync_playwright

from first_window import REPORTS, prepare
from probe import server
from workload import FIXTURES, HISTORY, ROOT, require, save

AS_OF = '2026-11-02T06:07:13Z'  # Same as #76-web-review, not the rolling performance workload.

SAVES = HISTORY / '76-native-review/data'
REFERENCES = {
    'full': ('model.csv', '58a0195ee4057b2dd9df462fe94a5b91a2641440df8532dcd90c89bbc80504a5'),
    'model': ('global-model.csv', '79d55dc528c9cfff890727793e592318098c27d96216641ee94c541c320b8a06'),
}


def check_download(path: Path, scope, locale, facts, result):
    data = path.read_bytes()
    result.update(bytes=len(data), sha256=hashlib.sha256(data).hexdigest(), crlf=data.count(b'\r\n'))
    if locale == 'en':
        name, expected = REFERENCES[scope]
        saved = (SAVES / name).read_bytes()
        require(hashlib.sha256(saved).hexdigest() == expected, f'Unexpected #76 Save As file: {name}')
        result.update(native_76=name, byte_equal=saved == data)
        require(result['byte_equal'], f'{scope}: Web differs from #76 {name}')

    require(data.startswith(b'\xef\xbb\xbf') and data.count(b'\xef\xbb\xbf') == 1, 'Invalid BOM')
    rest = data.replace(b'\r\n', b'')
    require(b'\r' not in rest and b'\n' not in rest, 'Invalid CSV line breaks')
    blocks = [list(csv.reader(io.StringIO(part, newline=''), strict=True))
              for part in data.decode('utf-8-sig').split('\r\n\r\n')]
    summary, daily, projects, models, sources, sessions = blocks
    headers = ([['Summary'], ['Metric', 'Value']] if locale == 'en' else [['汇总'], ['指标', '值']])
    require(summary[:2] == headers, 'Unexpected report language')
    rows = [(key, row) for key, row in facts if scope == 'full' or row['model'] == 'gpt-5']
    known = [row for _, row in rows if row['pricing_status'] != 'unpriced']
    result.update(sessions=len({key for key, _ in rows}), requests=len(rows),
                  tokens=sum(row['total_tokens'] for _, row in rows), priced=len(known),
                  known_usd=sum(row['cost_with_cache_usd'] for row in known))
    require([row[1] for row in summary[2:6]] == [str(result[k]) for k in
            ('sessions', 'requests', 'tokens', 'known_usd')], 'Summary disagrees with fixture')
    dates = sorted({row['event_at'][:10] for _, row in rows})
    require([row[0] for row in daily[2:]] == dates, 'Missing or repeated UTC day')
    for day, tokens, cost in daily[2:]:
        subset = [row for _, row in rows if row['event_at'][:10] == day]
        require(int(tokens) == sum(row['total_tokens'] for row in subset) and
                float(cost) == sum(row['cost_with_cache_usd'] for row in subset
                                   if row['pricing_status'] != 'unpriced'), 'Wrong UTC day')
    require(projects[2][0] == 'North' and sources[2][0] == 'codex', 'Missing detail')
    require(['Shared', '135', '0', '0.125'] in sessions[2:], 'Wrong shared session accounting')
    if scope == 'full':
        require(['ties', '2860', '0'] in models and ['sonnet', '0', '0'] in models and
                ['\'=synthetic,"routed"', '9', '0.25'] in models, 'Unpriced, zero or escaped model changed')
    else:
        require(models[2:] == [['gpt-5', '139', '0.125']], 'Not the global gpt-5 export')


def download_pair(browser, origin, locale, out, facts, receipt):
    lang = 'en' if locale == 'en' else 'zh-CN'
    with browser.new_context(locale='en-US' if locale == 'en' else lang, timezone_id='UTC',
                             service_workers='block', accept_downloads=True) as context:
        context.route('**/*', lambda route: route.continue_() if route.request.url.startswith(origin + '/')
                      else route.abort())
        page = context.new_page()
        page.set_default_timeout(10000)
        page.goto(f'{origin}/?range=all&timezone=UTC&as_of={AS_OF}#overview')
        total = page.locator('#overview-total')
        expect(total).to_have_text('3,028')
        if page.locator('html').get_attribute('lang') != lang:
            page.locator('#toggle-locale').click()
        expect(page.locator('html')).to_have_attribute('lang', lang)
        for scope in REFERENCES:
            if scope == 'model':
                page.locator('[data-stat-filter=model][data-value="gpt-5"]').press('Enter')
                expect(total).to_have_text('139')
            params = parse_qs(urlsplit(page.url).query)
            require(params.get('model') == (['gpt-5'] if scope == 'model' else None),
                    'Unexpected global model selection')
            with page.expect_download() as event:
                page.locator('#btn-export').press('Enter')
            download = event.value
            path = out / (scope + '.csv')
            download.save_as(path)
            result = {'locale': locale, 'suggested_filename': download.suggested_filename,
                      'model': params.get('model', [None])[0]}
            receipt['downloads'][path.relative_to(out if locale == 'en' else out.parent).as_posix()] = result
            check_download(path, scope, locale, facts, result)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('exe', 'db', 'out'):
        parser.add_argument('--' + key, type=lambda p: Path(p).resolve(), required=True)
    args = parser.parse_args()
    if args.out.is_relative_to(ROOT) or args.out.is_relative_to(args.db.parent):
        parser.error('Use a new external output directory outside the fixture directory')
    args.out.mkdir(parents=True, exist_ok=False)
    receipt = {'passed': False, 'utc': datetime.now(UTC).isoformat(), 'as_of': AS_OF, 'range': 'all',
               'timezone': 'UTC', 'downloads': {}}
    try:
        facts = runpy.run_path(str(FIXTURES / 'spec-69-accounting.py'))['make_events']()
        binaries = json.loads((REPORTS / 'spec-77/hotspots/win11-pair/edge/run.json').read_bytes())['binaries']
        with TemporaryDirectory(dir=args.out) as work:
            env, _ = prepare(args, Path(work), receipt)
            require(receipt['exe_sha256'] in {binaries[key]['cli'] for key in ('old', 'new')},
                    'Not a sealed #78/#93 Release CLI')
            env['LLMUSAGE_PRICING_REFRESH'] = 'off'
            # Playwright's driver creates its own scratch directory and Chromium
            # profile before launching Edge. Isolate it as well as both children.
            os.environ.clear()
            os.environ.update(env)
            with server(args.exe, work, env) as (_, conn), sync_playwright() as pw:
                origin = f'http://127.0.0.1:{conn.port}'
                with pw.chromium.launch(channel='msedge', headless=True, env=env, args=[
                    '--disable-background-networking', '--disable-component-update', '--disable-sync',
                    '--proxy-server=http://127.0.0.1:9', '--proxy-bypass-list=127.0.0.1',
                    '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
                ]) as browser:
                    receipt['edge'] = browser.version
                    download_pair(browser, origin, 'en', args.out, facts, receipt)
                    download_pair(browser, origin, 'zh', args.out / 'zh', facts, receipt)
        receipt['passed'] = True
    finally:
        save(args.out / 'receipt.json', receipt)
    print(json.dumps(receipt, indent=2))


if __name__ == '__main__':
    main()
