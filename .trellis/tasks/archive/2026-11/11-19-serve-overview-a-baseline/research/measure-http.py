"""Warm each endpoint once, then time five complete uncompressed loopback GETs."""
import argparse
import http.client
import json
import statistics
import time
from pathlib import Path
from urllib.parse import urlencode, urlsplit


def measure(base, output):
    url = urlsplit(base)
    results = {}
    for preset, window, days in [('1d','day',1), ('7d','week',7), ('all','all',366)]:
        rows = {}
        for endpoint, extra in [
            ('dashboard', {'scope':'interactive'}), ('home_overview', {'compact':'true'}),
            ('sessions', {'sort':'tokens','limit':10}), ('hour_of_week', {}),
            ('trends_daily', {}), ('heatmap', {'days':days}), ('activity', {}), ('tools', {}),
            ('optimize', {}), ('explorer', {'granularity':'day','metric':'attributed_cost_usd',
                                          'group_by':'source','limit':8,'include_other':'true'}),
            ('compare', {})
        ]:
            params = {'range':preset, 'timezone':'America/New_York', **extra}
            if endpoint != 'explorer':
                params['window'] = window
            path = '/api/' + endpoint + '?' + urlencode(params)
            samples = []
            for n in range(6):
                conn = http.client.HTTPConnection(url.hostname, url.port, timeout=12)
                t = time.perf_counter()
                conn.request('GET', path, headers={'Accept-Encoding':'identity'})
                response = conn.getresponse()
                body = response.read()
                ms = round(1000*(time.perf_counter()-t), 2)
                conn.close()
                payload = json.loads(body)
                support = payload.get('support', {}) if isinstance(payload,dict) else {}
                if n:
                    samples.append({'ms':ms,'bytes':len(body),'status':response.status,
                                    'support':support.get('level'),'supported':support.get('supported')})
            durations = [s['ms'] for s in samples]
            rows[endpoint] = {'median_ms':statistics.median(durations),'p95_ms':max(durations),
                              'median_bytes':statistics.median(s['bytes'] for s in samples),'samples':samples}
        results[preset] = rows
        output.write_text(json.dumps(results, indent=2)+'\n', encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('base')
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    measure(args.base, args.output)
