(() => {
  const trace = window.__bench = {start:performance.timeOrigin, requests:[], totals:[], clicks:[]};
  const native = !!window.__TAURI_INTERNALS__;
  const totalSelector = native ? '#overview .kpi-value' : '#overview-total';
  const logSelector = native ? '[data-testid^="logs-row-"]' : '[data-log-key]';
  const sessionSelector = '[data-session-id]';
  const encoder = new TextEncoder();
  let pending=null, previous='', previousLog='', checkQueued=false;
  function check(){
    checkQueued=false;
    const t=performance.now();
    const totalEl=document.querySelector(totalSelector);
    const txt=totalEl?.textContent||'';
    const number=txt.replace(/\D/g,'');
    if(number && number!==previous){
      trace.totals.push({at:t,number:Number(number),text:txt});
      previous=number;
    }
    const logEl=document.querySelector(logSelector);
    const row = logEl?.dataset.logKey || logEl?.dataset.testid || '';
    if (row && row!==previousLog) {trace.logs??=[]; trace.logs.push({at:t, row}); previousLog=row}
    const ranked=document.querySelector(sessionSelector);
    if(ranked && !trace.firstRank) trace.firstRank={at:t,session:ranked.dataset.sessionId};
    if(!pending)return;
    if(pending.preset && pending.feedback_at==null && pending.elem.getAttribute('aria-pressed')==='true') {
      pending.feedback_at=t;
      const current=pending;
      requestAnimationFrame(()=>current.frame_at=performance.now());
    }
    if(pending.destination==='logs' && logEl && location.hash==='#logs' && !pending.core_at) {
      pending.core_at=t;
    }
    if(pending.destination==='overview' && number && location.hash==='#overview' && !pending.core_at) {
      pending.core_at=t;
    }
  }
  function schedule(){ if(!checkQueued){checkQueued=true;queueMicrotask(check)} }
  new MutationObserver(schedule).observe(document,{childList:true,subtree:true,characterData:true,attributes:true,attributeFilter:['aria-pressed','aria-current']});
  window.addEventListener('hashchange',schedule);
  document.addEventListener('click',e=>{
    const elem=e.target.closest('a,button'); if(!elem)return;
    const id=elem.dataset.testid||'';
    const preset=elem.dataset.rangePreset||(/^range-(1d|7d|30d|all)$/.test(id) ?id.slice(6):'');
    const destination=elem.hash?.slice(1)||(elem.dataset.sessionId?'session-drill':null);
    const start=performance.now();
    pending={start,preset,destination,trusted:e.isTrusted,session:elem.dataset.sessionId||null};
    Object.defineProperty(pending,'elem',{value:elem,enumerable:false});
    trace.clicks.push(pending); schedule();
  },true);
  const baseFetch=window.fetch;
  window.fetch=async function(input, options){
    const url=new URL(input instanceof Request?input.url:input, location.href);
    const isIpc=url.hostname==='ipc.localhost'||url.protocol==='ipc:';
    if(!isIpc && !url.pathname.startsWith('/api/'))return baseFetch.call(this,input,options);
    const record={start:performance.now(),name:url.pathname.slice(1),query:url.search,channel:isIpc?'IPC':'HTTP',req_bytes:typeof options?.body==='string'?encoder.encode(options.body).length:0};
    trace.requests.push(record);
    if(isIpc && typeof options?.body==='string'){
      const args=JSON.parse(options.body);
      const r=args.request||{};
      if(r.filter) record.filter=r.filter;
      if(r.session) record.session=r.session;
      if(record.name==='fetch_quota')record.bypass_cache=args.bypassCache;
    }
    try{
      const response=await baseFetch.call(this,input,options);
      record.headers_at=performance.now();record.status=response.status;
      if(isIpc)record.ipc_status=response.headers.get('tauri-response');
      response.clone().arrayBuffer().then(body=>record.bytes=body.byteLength).catch(()=>record.bytes=null);
      for(const method of ['json','text','arrayBuffer']){
        const read=response[method].bind(response);
        response[method]=async(...args)=>{
          const data=await read(...args);
          record.end=performance.now();
          if(record.name==='fetch_quota') record.quota={hit:data.cache_hit,providers:data.report.outputs.length,diagnostics:data.report.diagnostics.length};
          if(record.name==='runtime_info') record.runtime={root:data.root_dir,schema:data.schema_version};
          return data;
        }
      }
      return response;
    }catch(e){record.end=performance.now(); record.failure=e.name;throw e}
  };
})();
