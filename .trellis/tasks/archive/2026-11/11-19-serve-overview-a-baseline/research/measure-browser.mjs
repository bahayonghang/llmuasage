// Use the project's existing background Chrome launcher and CDP transport without
// changing a product file. Run from the repository root on either revision.
import { readFile, writeFile, mkdir, rm } from 'node:fs/promises';
import { basename, join, resolve, dirname } from 'node:path';
import { tmpdir } from 'node:os';
import { once } from 'node:events';
const base = process.argv[2];
const out = resolve(process.argv[3]);
const count = Number(process.argv[4] ?? 5);
if (!base || ![0,1,5].includes(count)) throw Error('usage: node measure-browser.mjs URL DIRECTORY [0|1|5]');
const benchmark = await readFile('scripts/benchmark-dashboard-range.mjs', 'utf8');
const helpers = benchmark.slice(0,benchmark.indexOf('function browserClickBenchmarkExpression()'))
  + '\nexport {launchBrowser,findChrome,connectCdp,pageTarget};';
const {launchBrowser,findChrome,connectCdp,pageTarget} =
  await import('data:text/javascript;base64,' + Buffer.from(helpers).toString('base64'));
const probe = await readFile(new URL('./overview-probe.js',import.meta.url),'utf8');
const browser = await launchBrowser(findChrome());
let client;
try {
  client = await connectCdp(await pageTarget(browser.webSocketUrl));
  await client.send('Page.enable');
  await client.send('Runtime.enable');
  await client.send('Emulation.setDeviceMetricsOverride',{width:1280,height:800,deviceScaleFactor:1,mobile:false});
  await client.send('Emulation.setTimezoneOverride',{timezoneId:'America/New_York'});
  await client.send('Page.addScriptToEvaluateOnNewDocument',{source:
    "localStorage.setItem('llmusage:locale','zh');localStorage.setItem('llmusage:theme','dark');localStorage.setItem('llmusage:autoRefreshMs','0');"});
  async function navigate(query) {
    const loaded=client.once('Page.loadEventFired');
    await client.send('Page.navigate',{url:base+'/?'+query});
    await loaded;
  }
  async function evaluate(expression) {
    const r=await client.send('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});
    if(r.exceptionDetails) throw Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r.result.value;
  }
  async function screenshot(name) {
    const {data}=await client.send('Page.captureScreenshot',{format:'png'});
    await writeFile(join(out,name),Buffer.from(data,'base64'));
  }
  async function json(name,value) {
    await writeFile(join(out,name),JSON.stringify(value,null,2)+'\n');
  }
  await mkdir(out,{recursive:true});
  const samples=[];
  for(let pass=0;pass<count;pass++) {
    await navigate('range=30d&pass='+pass);
    samples.push(await evaluate(probe+'\nmeasureClicks()'));
    await json('browser.json',samples);
  }
  for(const range of ['1d','7d','all']) {
    await navigate('range='+range);
    const info=await evaluate(probe+'\nscreenshotState()');
    info.browser=(await client.send('Browser.getVersion')).product;
    if(info.viewport.join('x')!=='1280x800' || info.timezone!=='America/New_York') throw Error('Environment mismatch');
    await screenshot('overview-'+range+'.png');
    if(range==='1d') {
      await evaluate("document.querySelector('#summary-cards').scrollIntoView({block:'start',behavior:'instant'})");
      await screenshot('overview-1d-lower.png');
    }
    await json('state-'+range+'.json',info);
  }
} finally {
  const closed=browser.child.exitCode===null ? once(browser.child,'exit') : Promise.resolve();
  await client?.send('Browser.close').catch(()=>{});
  await Promise.race([closed,new Promise(resolve=>setTimeout(resolve,2000))]);
  if(browser.child.exitCode===null) {browser.child.kill(); await closed;}
  if(dirname(browser.profile)!==tmpdir() || !basename(browser.profile).startsWith('llmusage-range-benchmark-')) throw Error('Unexpected temp profile');
  await rm(browser.profile,{recursive:true,force:true,maxRetries:8,retryDelay:200});
}
