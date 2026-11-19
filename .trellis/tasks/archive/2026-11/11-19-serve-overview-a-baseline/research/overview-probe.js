async function measureClicks() {
  const {getRuntimeState} = await import('/assets/runtime.js');
  const sleep = ms => new Promise(resolve => setTimeout(resolve,ms));
  const wait = async predicate => {
    const until = performance.now() + 30000;
    while (!predicate()) {
      if (performance.now() > until) throw Error('Dashboard did not settle');
      await sleep(8);
    }
  };
  await wait(() => getRuntimeState()?.loadState.phase === 'complete');
  const result = [];
  for (const range of ['1d','7d','all']) {
    const state = getRuntimeState();
    const generation = state.reloadGeneration;
    const button = document.querySelector('[data-range-preset="' + range + '"]');
    performance.clearResourceTimings();
    const started = performance.now();
    const elapsed = () => Math.round((performance.now()-started)*10)/10;
    button.click();
    await wait(() => button.getAttribute('aria-pressed') === 'true');
    const feedback = elapsed();
    const home = ['home_overview','hour_of_week','top_sessions','trends_daily'];
    if (range !== '1d') home.push('heatmap');
    await wait(() => state.reloadGeneration > generation && home.every(key => state.loadState.settledSections.includes(key)));
    // The load reducer and renderSecondarySection run synchronously in one callback.
    const homeReady = elapsed();
    await wait(() => state.loadState.phase === 'complete' && !state.secondaryRefreshing);
    const complete = elapsed();
    const operations = performance.getEntriesByType('resource')
      .filter(entry => entry.name.includes('/api/') && entry.startTime >= started)
      .map(entry => ({
        endpoint:new URL(entry.name).pathname.replace('/api/',''),
        start_ms:Math.round((entry.startTime-started)*10)/10,
        end_ms:Math.round((entry.responseEnd-started)*10)/10,
        bytes:entry.decodedBodySize
      })).sort((a,b) => a.start_ms-b.start_ms);
    if (!operations.some(item=>item.endpoint==='dashboard') || !operations.some(item=>item.endpoint==='home_overview')) {
      throw Error('Missing live requests for ' + range);
    }
    result.push({range,feedback_ms:feedback,home_ready_ms:homeReady,complete_ms:complete,
      degraded:state.loadState.degradedSections,operations});
  }
  return result;
}

async function screenshotState() {
  const {getRuntimeState} = await import('/assets/runtime.js');
  const limit=performance.now()+30000;
  while(getRuntimeState()?.loadState.phase!=='complete') {
    if(performance.now()>limit) throw Error('Screenshot did not settle');
    await new Promise(resolve=>setTimeout(resolve,10));
  }
  // Preserve grid dimensions while removing session identifiers from screenshots.
  const privacy=document.createElement('style');
  privacy.textContent='#top-sessions .top-session-context { visibility:hidden }';
  document.head.append(privacy);
  const $=s=>document.querySelector(s), $$=s=>document.querySelectorAll(s);
  return {
    timezone:Intl.DateTimeFormat().resolvedOptions().timeZone,viewport:[innerWidth,innerHeight],
    locale:document.documentElement.lang,theme:document.documentElement.dataset.theme,
    badges:$$('#hero-meta .agent-badge').length,summary_cards:$$('#summary-cards .summary-card').length,
    hour_cells:$$('#hour-of-week .hm-cell').length,sessions:$$('#top-sessions .top-session-row').length,
    lower_empty:['summary-cards','hour-of-week','top-sessions','trends-daily'].map(id=>$('#'+id+' .empty-state')?.textContent.trim() || null),
    status:$('#status-panel')?.innerText.trim() || null
  };
}
