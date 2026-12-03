"""First true cold process in UTC. Set the CDP timezone prior to delivering the HTML.
Use an empty tag per run. The explicit gate interval is reported with startup observations.
"""
from common import *
from native_rect import window_info
import http.server, functools, socket, threading, websocket, psutil
import argparse
parser=argparse.ArgumentParser()
parser.add_argument('--host',type=Path,default=None)
parser.add_argument('--dist',type=Path,default=None)
parser.add_argument('--total-selector',default='#overview .kpi-value',help='selector containing the complete numeric Token total')
parser.add_argument('--tag',required=True)
args=parser.parse_args()
args.host=(args.host or input_path('HOST')).resolve()
args.dist=(args.dist or input_path('DIST')).resolve()
work=fresh_workspace(args.tag+'-native-cold')
env=isolate(work.name)
backup(FIXTURE,Path(env['LLMUSAGE_HOME'])/'llmusage.db')
f={k:None for k in ['source','model','since','until','project_hash','host_id','timezone']}
save(Path(env['LLMUSAGE_HOME'])/'desktop.json',{'theme':'dark','locale':'en','auto_refresh_ms':0,'window':'all','range_preset':'all','filter':f})
probe=(TOOLS/'probe.js').read_text(encoding='utf8')
probe=probe.replace("'#overview .kpi-value'",json.dumps(args.total_selector))
with socket.socket() as s:s.bind(('127.0.0.1',0)); port=s.getsockname()[1]
def rpc(ws,method,params,id):
    ws.send(json.dumps({'id':id,'method':method,'params':params}))
    while True:
        message=json.loads(ws.recv())
        if message.get('id')==id:
            if 'error' in message:raise RuntimeError(str(message['error']))
            return message['result']
def page_socket():
    for _ in range(100):
        try:
            with urllib.request.urlopen(f'http://127.0.0.1:{port}/json/list',timeout=.1) as r:
                url=next(t['webSocketDebuggerUrl'] for t in json.load(r) if t['type']=='page')
            return websocket.create_connection(url,timeout=4,suppress_origin=True)
        except (OSError, StopIteration):time.sleep(.005)
    raise RuntimeError('no page debug target')
gate={}
class Assets(http.server.SimpleHTTPRequestHandler):
    def log_message(self,*a):pass
    def do_GET(self):
        if self.path.split('?')[0] not in ('/','/index.html'):return super().do_GET()
        body=(args.dist/'index.html').read_text(encoding='utf8').replace('<head>','<head><script>'+probe+'</script>',1).encode('utf8')
        gate['start_ms']=time.time()*1000
        gate['ws']=page_socket()
        rpc(gate['ws'],'Emulation.setTimezoneOverride',{'timezoneId':'UTC'},1)
        self.send_response(200);self.send_header('Content-Type','text/html; charset=utf-8');self.send_header('Content-Length',str(len(body)));self.end_headers()
        gate['end_ms']=time.time()*1000
        self.wfile.write(body)
server=http.server.ThreadingHTTPServer(('127.0.0.1',43173),functools.partial(Assets,directory=str(args.dist)))
threading.Thread(target=server.serve_forever,daemon=True).start()
env['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS']=f'--remote-debugging-port={port} --disable-background-networking'
startup=subprocess.STARTUPINFO();startup.dwFlags|=subprocess.STARTF_USESHOWWINDOW;startup.wShowWindow=4
process=None
with (work/'process.log').open('w',encoding='utf8') as log:
    try:
        launch=time.time()*1000
        process=subprocess.Popen([args.host],env=env,cwd=work,stdout=log,stderr=log,creationflags=FLAGS,startupinfo=startup)
        for i in range(500):
            if 'end_ms' in gate:break
            if process.poll() is not None:raise RuntimeError('host exited')
            time.sleep(.02)
        ws=gate['ws']
        result=None
        for i in range(80):
            js="""(()=>{const t=window.__bench,r=t?.requests;if(!r?.length || !t.totals.some(x=>x.number===528240) || !r.every(x=>x.end && Number.isFinite(x.bytes)) || performance.now()-Math.max(...r.map(x=>x.end))<350)return null;const nav=performance.getEntriesByType('navigation')[0];return {trace:t,timezone:Intl.DateTimeFormat().resolvedOptions().timeZone,viewport:[innerWidth,innerHeight,devicePixelRatio],responseStart:nav.responseStart}})()"""
            result=rpc(ws,'Runtime.evaluate',{'expression':js,'returnByValue':True},i+2).get('result',{}).get('value')
            if result:break
            time.sleep(.05)
        assert result and result['timezone']=='UTC' and result['trace']['totals'][0]['number']==528240
        trace=result['trace']
        assert any(x.get('runtime',{}).get('root') and Path(x['runtime']['root']).resolve()==Path(env['LLMUSAGE_HOME']).resolve() for x in trace['requests'])
        result.update(window=window_info(process.pid),html_timezone_gate_ms=round(gate['end_ms']-gate['start_ms'],2),launch_epoch_ms=launch,launch_to_correct_ms=round(trace['start']+trace['totals'][0]['at']-launch,2),first_byte_to_correct_ms=round(trace['totals'][0]['at']-result['responseStart'],2),finished=now(),fixture=digest(FIXTURE))
        save(work/'result.json',result)
        print(json.dumps({k:v for k,v in result.items() if k!='trace'}))
    finally:
        if 'ws' in gate:gate['ws'].close()
        server.shutdown();server.server_close()
        child=psutil.Process(process.pid).children(recursive=True) if process and process.poll() is None else []
        stop(process)
        for p in reversed(child):
            try:p.terminate()
            except psutil.NoSuchProcess: pass
        psutil.wait_procs(child,timeout=5)

