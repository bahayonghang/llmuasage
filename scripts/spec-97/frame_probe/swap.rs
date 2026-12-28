// Diagnostic only. A successful Present is never counted as a displayed frame.
fn spec97_observe(chain: &IDXGISwapChain1) {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Dxgi::DXGI_FRAME_STATISTICS;
    type Target = (IDXGISwapChain1, u32);
    thread_local! {
        static WATCH:Option<mpsc::Sender<Target>>={
            let (tx,rx)=mpsc::channel::<Target>();
            std::thread::Builder::new().name("spec97-stats".to_owned()).spawn(move ||{
                let mut pending=None;
                let mut last=None;
                let mut deadline=Instant::now();
                loop {
                    if pending.is_none() {
                        let Ok(next)=rx.recv() else{break};
                        pending=Some(next);
                        deadline=Instant::now()+Duration::from_millis(300);
                    }
                    match rx.recv_timeout(Duration::from_millis(2)){
                        Ok(next)=>{pending=Some(next);deadline=Instant::now()+Duration::from_millis(300);},
                        Err(mpsc::RecvTimeoutError::Disconnected)=>break,
                        Err(mpsc::RecvTimeoutError::Timeout)=>{},
                    }
                    let Some((chain,expected))=pending.as_ref() else{continue};
                    let mut stats=DXGI_FRAME_STATISTICS::default();
                    let before=gpui::spec97::tick();
                    let result=unsafe{chain.GetFrameStatistics(&mut stats)};
                    let elapsed=gpui::spec97::tick()-before;
                    let key=(stats.PresentCount,stats.PresentRefreshCount,stats.SyncRefreshCount,stats.SyncQPCTime);
                    if let Err(error)=result{
                        gpui::spec97::metric("stats.error",error.code().0 as i64,*expected as i64,elapsed,0);
                    }else if last!=Some(key){
                        gpui::spec97::metric("stats.refresh",key.0 as i64,key.1 as i64,key.2 as i64,key.3);
                        gpui::spec97::metric("stats.cost",before,elapsed,*expected as i64,0);
                        last=Some(key);
                    }
                    if (key.0==*expected && key.1>0 && key.2>=key.1) || Instant::now()>=deadline {
                        pending=None;
                    }
                }
            }).ok().map(|_|tx)
        };
    }
    match unsafe { chain.GetLastPresentCount() } {
        Ok(id) => {
            gpui::spec97::metric("dxgi.id", id as i64, 0, 0, 0);
            WATCH.with(|tx| {
                if let Some(sender) = tx {
                    let _ = sender.send((chain.clone(), id));
                }
            });
        }
        Err(e) => gpui::spec97::metric("dxgi.error", e.code().0 as i64, 0, 0, 0),
    }
}
