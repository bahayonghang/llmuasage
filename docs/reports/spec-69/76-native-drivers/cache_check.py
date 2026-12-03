"""A second SQLite connection commits between visits while the same native window stays open."""
from collections import Counter
from contextlib import closing
from pathlib import Path
import sqlite3

from host import arguments, open_host, requests, save_json, settled
from interaction import total


def check(page, env, original):
    db = Path(env["LLMUSAGE_HOME"]) / "llmusage.db"
    total(page,3028)
    page.locator("[data-stat-trend]").wait_for()
    settled(page)
    receipt = {}
    def visit(name, check, stage):
        i = len(requests(page))
        page.get_by_test_id("nav-"+name).click()
        page.wait_for_function("i=>__bench.requests.length>i",arg=i)
        settled(page)
        check()
        calls = Counter(r["name"] for r in requests(page,i))
        receipt[stage] = dict(calls)
        return calls
    records = lambda: page.locator("[data-event-key]").first.wait_for()
    sessions = lambda: page.locator("[data-recent-id]").first.wait_for()
    visit("records",records,"first_records")
    visit("sessions",sessions,"first_sessions")
    for name, check in (("overview",lambda:total(page,3028)),("records",records),("sessions",sessions)):
        assert visit(name,check,"hot_"+name) == {"runtime_info":1}, receipt
    # A bucket-only edit must also invalidate distributions built from the half-hour table.
    with closing(sqlite3.connect(db)) as conn, conn:
        before = conn.execute("SELECT revision FROM usage_revision WHERE id=1").fetchone()
        assert conn.execute("UPDATE usage_bucket_30m SET total_tokens=total_tokens+3 WHERE rowid=(SELECT min(rowid) FROM usage_bucket_30m)").rowcount==1
    with closing(sqlite3.connect(db)) as conn:
        assert conn.execute("SELECT revision FROM usage_revision WHERE id=1").fetchone() == before
    assert visit("records",records,"external_bucket_commit")["heatmap"] == 1
    with closing(sqlite3.connect(db)) as conn, conn:
        assert conn.execute("UPDATE usage_event SET total_tokens=total_tokens+4 WHERE event_key='codex:exact'").rowcount==1
    assert visit("overview",lambda:total(page,3032),"external_event_commit")["statistics_summary"] == 1
    # The history page's cursor is checked immediately after a commit, even during the hot interval.
    visit("sessions",lambda:page.locator("[data-recent-retry]").wait_for(),"expired_first_cursor")
    assert page.locator("[data-recent-id]").count() == 0
    page.locator("[data-recent-retry]").press("Enter")
    sessions()
    page.locator("[data-recent-next]").press("Enter")
    page.wait_for_function("document.activeElement?.hasAttribute('data-recent-id')")
    settled(page)
    visit("overview",lambda:total(page,3032),"leave_second_page")
    with closing(sqlite3.connect(db)) as conn, conn:
        assert conn.execute("UPDATE usage_event SET session_label='External synthetic edit' WHERE event_key='codex:exact'").rowcount==1
    visit("sessions",lambda:page.locator("[data-recent-retry]").wait_for(),"stale_history_from_external_writer")
    assert page.locator("[data-recent-id]").count()==0
    page.locator("[data-recent-retry]").press("Enter")
    sessions()
    assert page.locator("[data-recent-prev]").is_disabled()
    receipt["recovered_page"] = 1
    # Restore the unmodified fixture through SQLite's live backup API while the monitor remains open.
    with closing(sqlite3.connect(original.resolve().as_uri()+"?mode=ro",uri=True)) as src, closing(sqlite3.connect(db)) as dst:
        src.backup(dst)
    assert visit("overview",lambda:total(page,3028),"online_restore")["statistics_summary"] == 1
    assert all("quota" not in r["name"] for r in requests(page))
    return receipt


if __name__=="__main__":
    args=arguments(__doc__)
    assert args.mode=="interaction"
    with open_host(args) as (page,env,proc,metadata):
        save_json(args.output/"76-native-cache.json",{"runtime":metadata,"checks":check(page,env,args.database)})
