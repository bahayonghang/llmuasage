from common import *
from native_rect import window_info
from contextlib import contextmanager
import argparse, functools, http.server, threading, socket, re
from playwright.sync_api import sync_playwright
import psutil
parser=argparse.ArgumentParser()
parser.add_argument('mode',choices=['web','native','rounds'])
parser.add_argument('--tag',default='baseline')
parser.add_argument('--cli',type=Path,default=None)
parser.add_argument('--native',type=Path,default=None)
parser.add_argument('--dist',type=Path,default=None)
args=parser.parse_args()
if args.mode=='native':
    args.native=(args.native or input_path('HOST')).resolve()
    args.dist=(args.dist or input_path('DIST')).resolve()
else:
    args.cli=(args.cli or input_path('CLI')).resolve()
    EDGE=input_path('EDGE')
if args.mode=='rounds':
    REPO=input_path('REPO')
    NODE=shutil.which('node')
    if not NODE:raise SystemExit('Node is required for the stored range protocol.')
work=fresh_workspace(f'{args.tag}-{args.mode}')
env=isolate(work.name)
log=work/'process.log'
if (work/'result.json').exists(): raise SystemExit('use a fresh tag for each completed run')
backup(FIXTURE,Path(env['LLMUSAGE_HOME'])/'llmusage.db')
probe=(TOOLS/'probe.js').read_text(encoding='utf8')
expect=json.loads((PACKAGE/'fixture.json').read_text())['oracle']
class PortServer(http.server.ThreadingHTTPServer):
    daemon_threads=True
def free_port():
    with socket.socket() as s: s.bind(('127.0.0.1',0)); return s.getsockname()[1]
def native_prefs():
    f={"source":None,"model":None,"since":None,"until":None,"project_hash":None,"host_id":None,"timezone":None}
    save(Path(env['LLMUSAGE_HOME'])/'desktop.json',{"theme":"dark","locale":"en","filter":f,"range_preset":"all","window":"all","auto_refresh_ms":0})
def start_native():
    class Assets(http.server.SimpleHTTPRequestHandler):
        def log_message(self,*args): pass
        def do_GET(self):
            if self.path.split('?')[0] not in ('/','/index.html'): return super().do_GET()
            body=(args.dist/'index.html').read_text(encoding='utf8').replace('<head>','<head><script>'+probe+'</script>',1).encode('utf8')
            self.send_response(200); self.send_header('Content-Type','text/html; charset=utf-8'); self.send_header('Content-Length',str(len(body))); self.end_headers();self.wfile.write(body)
    server=PortServer(('127.0.0.1',43173),functools.partial(Assets,directory=str(args.dist)))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    return server
def quiet(page):
    page.wait_for_function("""() => {
      const t=performance.now(), r=window.__bench.requests;
      return r.length && r.every(x=>x.end!==undefined && (x.bytes!==undefined || x.failure)) && t-Math.max(...r.map(x=>x.end))>350;
    }""", timeout=30000)
def values(page):
    return page.evaluate('window.__bench')
def do_action(page,selector):
    loc=page.locator(selector).first
    loc.click(timeout=15000)
    page.wait_for_timeout(50)
    quiet(page)
def descend(page):
    native=args.mode=='native'
    nav=lambda x:f'nav a[href="#{x}"]'
    row=('[data-testid^="logs-row-"]' if native else '[data-log-key]')
    actions=[]
    for name,sel in [('first-records',nav('logs')),('return-overview',nav('overview')),('first-ranked-session-drill','[data-session-id]'),('return-overview-after-rank',nav('overview')),('hot-records',nav('logs')),('hot-overview',nav('overview'))]:
        before=page.evaluate('({r:__bench.requests.length,c:__bench.clicks.length,t:performance.now()})')
        do_action(page,sel)
        if name in ['first-records','first-ranked-session-drill','hot-records']:
            page.locator(row).first.wait_for(state='attached')
        actions.append({'name':name,'before':before,'after':page.evaluate('({r:__bench.requests.length,c:__bench.clicks.length,t:performance.now()})'),
        'hash':page.evaluate('location.hash'),'first_row':page.locator(row).first.get_attribute('data-testid' if native else 'data-log-key') if page.locator(row).count() else None})
    return actions
def range_rounds(page,native,count):
    for n in range(count):
        for preset in ['7d','30d','all','1d']:
            sel=f'[data-testid="range-{preset}"]' if native else f'[data-range-preset="{preset}"]'
            before=page.evaluate('__bench.totals.length')
            page.locator(sel).click()
            total=expect[preset]['result']['total_tokens']
            page.wait_for_function('([i,t])=>__bench.totals.slice(i).some(x=>x.number===t)',arg=[before,total],timeout=20000)
            quiet(page)
def killed_tree(proc):
    if proc is None:return
    try: children=psutil.Process(proc.pid).children(recursive=True)
    except psutil.NoSuchProcess: children=[]
    stop(proc)
    for p in reversed(children):
        try:p.terminate()
        except psutil.NoSuchProcess:pass
    psutil.wait_procs(children,timeout=4)
def legacy_bench(url):
    script=(REPO/'scripts/benchmark-dashboard-range.mjs').read_text(encoding='utf8')
    script=script.replace("url.searchParams.set('scope', 'interactive');","url.searchParams.set('scope', 'interactive');\n  url.searchParams.set('timezone','UTC');")
    script=script.replace("const loaded = client.once('Page.loadEventFired');","await client.send('Emulation.setTimezoneOverride',{timezoneId:'UTC'});\n    const loaded = client.once('Page.loadEventFired');")
    script=script.replace("client.send('Network.enable'),","client.send('Network.enable'),\n      client.send('Emulation.setDeviceMetricsOverride',{width:1440,height:900,deviceScaleFactor:1,mobile:false}),")
    instrument=work/'benchmark-dashboard-range.mjs';instrument.write_text(script,encoding='utf8')
    for r in range(1,6):
        with (work/f'round-{r}.log').open('w',encoding='utf8') as log:
            subprocess.run([NODE,instrument,'--url',url,'--iterations','5','--chrome',EDGE,'--output',work/f'round-{r}.json'],stdout=log,stderr=log,check=True,env={**os.environ, "TEMP":env["TEMP"], "TMP":env["TMP"]},creationflags=FLAGS)
def run():
    started=now(); server=proc=browser=None; result={}
    with log.open('w',encoding='utf8') as logfile:
        try:
            if args.mode=='native':
                native_prefs(); server=start_native(); port=free_port()
                env['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS']=f'--remote-debugging-port={port} --disable-background-networking --force-timezone-for-testing=UTC'
                start_epoch=time.time()*1000
                startup=subprocess.STARTUPINFO();startup.dwFlags|=subprocess.STARTF_USESHOWWINDOW;startup.wShowWindow=4
                proc=subprocess.Popen([args.native],env=env,cwd=work,stdout=logfile,stderr=logfile,startupinfo=startup,creationflags=FLAGS)
                wait_url(f'http://127.0.0.1:{port}/json/version')
            else:
                port=free_port()
                proc=subprocess.Popen([args.cli,'serve','--no-open','--port',str(port)],env=env,cwd=work,stdout=logfile,stderr=logfile,creationflags=FLAGS)
                url=f'http://127.0.0.1:{port}/'
                wait_url(url)
                if args.mode=='rounds':return legacy_bench(url)
            with sync_playwright() as p:
                if args.mode=='native':
                    browser=p.chromium.connect_over_cdp(f'http://127.0.0.1:{port}')
                    ctx=browser.contexts[0]
                    page=ctx.pages[0]
                    page.wait_for_function('window.__bench && window.__TAURI_INTERNALS__')
                else:
                    browser=p.chromium.launch(executable_path=EDGE,headless=True,args=['--disable-background-networking'])
                    ctx=browser.new_context(timezone_id='UTC',viewport={'width':1440,'height':900},locale='en-US')
                    ctx.add_init_script(probe)
                    ctx.add_init_script("localStorage.setItem('llmusage:locale','en')")
                    page=ctx.new_page()
                    page.goto(url+'?range=all&window=all&timezone=UTC')
                page.wait_for_function('__bench.totals.some(x=>x.number===528240)')
                quiet(page)
                info=page.evaluate('({ua:navigator.userAgent,timezone:Intl.DateTimeFormat().resolvedOptions().timeZone,inner:[innerWidth,innerHeight],dpr:devicePixelRatio})')
                cold=values(page)
                result={'started':started,'build':'locked debug','info':info,'fixture':digest(FIXTURE),'cold':cold}
                if args.mode=='native':
                    result['window']=window_info(proc.pid)
                    result['process_start_epoch_ms']=start_epoch
                    result['launch_to_first_correct_dom_ms']=cold['start']+cold['totals'][0]['at']-start_epoch
                    if not any(x.get('runtime',{}).get('root') and Path(x['runtime']['root']).resolve()==Path(env['LLMUSAGE_HOME']).resolve() for x in cold['requests']):raise AssertionError('wrong native root or IPC unavailable')
                    if info['timezone']!='UTC':
                        cdp=ctx.new_cdp_session(page);cdp.send('Emulation.setTimezoneOverride',{'timezoneId':'UTC'})
                        result['initial_process_local_zone']=info['timezone']
                        page.reload(); page.wait_for_function('__bench.totals.some(x=>x.number===528240)');quiet(page)
                        result['cold_utc_document']=values(page)
                page.screenshot(path=work/'cold.png',animations='allow')
                result['actions']=descend(page)
                if args.mode=='native':range_rounds(page,True,5)
                result['trace']=values(page);result['finished']=now()
                result['final_zone']=page.evaluate('Intl.DateTimeFormat().resolvedOptions().timeZone')
                save(work/'result.json',result)
                if args.mode=='web': browser.close()
        finally:
            if server:server.shutdown();server.server_close()
            killed_tree(proc)
if __name__=='__main__': run()

