use super::*;
use llmusage::Fixture;
use rusqlite::{ErrorCode, functions::FunctionFlags};

const WATCHDOG: Duration = Duration::from_secs(5);

#[test]
fn cancellation_interrupts_running_sql_and_allows_another_query() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    let db = fixture.store().open_connection()?;
    let (running, started) = mpsc::sync_channel(1);
    db.create_scalar_function("started", 0, FunctionFlags::SQLITE_UTF8, move |_| {
        running.send(()).unwrap();
        Ok(0_i64)
    })?;
    let workers = Workers::new(1);
    let cancel = Cancel::default();
    let (finished, stopped) = mpsc::sync_channel(1);
    let caller = thread::spawn({
        let workers = workers.clone();
        let cancel = cancel.clone();
        move || {
            workers.run(&cancel, WATCHDOG, move |task| {
                task.register(db.get_interrupt_handle())?;
                let result = db.query_row(
                    "WITH RECURSIVE counter(n) AS (VALUES(started()) UNION ALL
                     SELECT n+1 FROM counter WHERE n<100000000) SELECT SUM(n) FROM counter",
                    [],
                    |row| row.get::<_, i64>(0),
                );
                finished
                    .send(result.as_ref().err().and_then(|e| e.sqlite_error_code()))
                    .unwrap();
                Ok(result?)
            })
        }
    });
    started.recv_timeout(WATCHDOG)?;
    cancel.cancel();
    assert_eq!(caller.join().unwrap(), Err(LoadError::Cancelled));
    assert_eq!(
        stopped.recv_timeout(WATCHDOG)?,
        Some(ErrorCode::OperationInterrupted)
    );
    let db = fixture.store().open_connection()?;
    let count = workers.run(&Cancel::default(), WATCHDOG, move |_| {
        Ok(db.query_row("SELECT COUNT(*) FROM usage_event", [], |row| {
            row.get::<_, i64>(0)
        })?)
    });
    assert_eq!(count, Ok(0));
    Ok(())
}

#[test]
fn deadline_returns_before_a_blocked_sql_function_releases_its_slot() -> anyhow::Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_dashboard(1)?;
    let db = fixture.store().open_connection()?;
    let (entered, started) = mpsc::sync_channel(1);
    let (release, resume) = mpsc::sync_channel(1);
    db.create_scalar_function("hold", 0, FunctionFlags::SQLITE_UTF8, move |_| {
        entered.send(()).unwrap();
        let released = resume.recv_timeout(WATCHDOG).is_ok();
        Ok(released)
    })?;
    let workers = Workers::new(1);
    let result = workers.run_with(
        &Cancel::default(),
        Budget::section(Duration::from_millis(300)),
        move |task| {
            task.register(db.get_interrupt_handle())?;
            Ok(db.query_row("SELECT hold() FROM usage_event", [], |row| {
                row.get::<_, bool>(0)
            })?)
        },
    );
    assert_eq!(result, Err(LoadError::Timeout));
    started.try_recv()?;
    let read = |timeout| {
        let store = fixture.store().clone();
        workers.run(&Cancel::default(), timeout, move |_| {
            Ok(store.open_connection()?.query_row(
                "SELECT total_tokens FROM usage_event",
                [],
                |row| row.get::<_, i64>(0),
            )?)
        })
    };
    assert_eq!(read(Duration::from_millis(50)), Err(LoadError::Timeout));
    release.send(())?;
    assert_eq!(read(WATCHDOG), Ok(15));
    Ok(())
}
