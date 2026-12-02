"""Check real job recovery in an empty temporary home using the dashboard and its status API."""

import json
import os
import re
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from playwright.sync_api import expect, sync_playwright


def held_route(page, routes):
    for _ in range(100):
        if routes:
            return routes[0]
        page.wait_for_timeout(10)
    raise AssertionError("Expected a pending intercepted request")


def wait_for_terminal(page, url, expected):
    for _ in range(100):
        response = page.request.get(url)
        job = response.json()
        if job["status"] in {"failed", "completed", "cancelled"}:
            assert job["status"] == expected, job
            return response
        time.sleep(0.05)
    raise AssertionError(f"Registry did not reach {expected}: {job}")


def check_late_job(browser, url, runtime, cancel):
    page = browser.new_page(viewport={"width": 390, "height": 844})
    page.clock.install()
    page.goto(url + "/?source=codex")
    center = page.locator("#sync-command-center")
    action = center.locator('[data-sync-command-center-action="sync"]')
    expect(action).to_be_enabled()
    toolbar = page.locator("#btn-sync")
    held_start = []
    page.route("**/api/jobs", lambda route: held_start.append(route))
    status_url = None

    def interrupt(route):
        nonlocal status_url
        status_url = route.request.url
        route.fulfill(status=503, json={"error": {"message": "Synthetic status interruption"}})

    page.route(re.compile(r"/api/jobs/[^/]+$"), interrupt, times=1)
    connection = sqlite3.connect(runtime / "llmusage.db")
    try:
        connection.execute("BEGIN IMMEDIATE")
        with page.expect_request("**/api/jobs"):
            toolbar.press("Enter")
        expect(toolbar).to_be_focused()
        page.keyboard.press("Enter")
        if not cancel:
            page.keyboard.press("Tab")
            away = page.locator(":focus").element_handle()
            assert away and away.evaluate("el => el.id !== 'btn-sync'")
        held_route(page, held_start).continue_()
        expect(center.locator('[data-state="running"]')).to_be_visible()
        page.clock.fast_forward(31 * 60 * 1000)
        expect(center.get_by_role("alert")).to_contain_text("Synthetic status interruption")
        assert page.request.get(status_url).json()["status"] == "running"
        if cancel:
            expect(toolbar).to_be_focused()
            with page.expect_response(re.compile(r"/api/jobs/[^/]+/cancel$")) as response:
                page.keyboard.press("Enter")
            assert response.value.json()["snapshot"]["status"] == "cancelling"
            expect(toolbar).to_be_focused()
    finally:
        connection.rollback()
        connection.close()

    terminal = "cancelled" if cancel else "completed"
    wait_for_terminal(page, status_url, terminal)
    page.clock.fast_forward(60_000)
    expect(center.locator(f'[data-state="{terminal}"]')).to_be_visible(timeout=3500)
    expect(action).to_be_enabled()
    expect(center.get_by_role("alert")).to_have_count(0)
    assert len(held_start) == 1
    if cancel:
        expect(toolbar).to_be_focused()
    else:
        assert away.evaluate("el => el === document.activeElement")
    print(f"Real job reached {terminal} after the 31-minute browser clock advance; action and focus recovered.")
    page.close()


def check_superseded_poll(browser, url, runtime):
    page = browser.new_page(viewport={"width": 390, "height": 844})
    page.goto(url + "/?source=codex")
    center = page.locator("#sync-command-center")
    action = center.locator('[data-sync-command-center-action="sync"]')
    status = re.compile(r"/api/jobs/[^/]+$")
    held = []
    page.route(status, lambda route: held.append(route), times=1)
    with page.expect_request(status):
        action.press("Enter")
    old = held_route(page, held)
    finished = wait_for_terminal(page, old.request.url, "completed")
    # The backend returns the existing terminal snapshot to the cancellation request.
    action.press("Enter")
    expect(center.locator('[data-state="completed"]')).to_be_visible()

    connection = sqlite3.connect(runtime / "llmusage.db")
    try:
        connection.execute("BEGIN IMMEDIATE")
        action.press("Enter")
        expect(center.locator('[data-state="running"]')).to_be_visible()
        with page.expect_response(old.request.url):
            old.fulfill(response=finished)
        page.evaluate("() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
        expect(center.locator('[data-state="running"]')).to_be_visible(timeout=300)
        expect(action).to_be_enabled()
        action.press("Enter")
    finally:
        connection.rollback()
        connection.close()
    expect(center.locator('[data-state="cancelled"]')).to_be_visible(timeout=15000)
    print("Delayed completion from the previous job left the new running job cancellable.")
    # Replay the registry's actual missing-job response, as after a server restart.
    missing = page.request.get(url + "/api/jobs/retired-fixture")
    assert missing.status == 404
    page.route(status, lambda route: route.fulfill(response=missing), times=1)
    action.press("Enter")
    expect(page.locator("#btn-sync")).to_have_attribute("data-job-status", "idle")
    expect(action).to_be_enabled()
    print("A missing registry entry cleared the local job and enabled sync.")
    page.close()


def check(binary, root):
    home = root / "empty-user"
    home.mkdir()
    runtime = root / "usage"
    env = {key: os.environ[key] for key in ("SystemRoot", "WINDIR", "SystemDrive", "COMSPEC", "PATHEXT") if key in os.environ}
    env.update({key: str(home) for key in (
        "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "TMP", "TEMP", "PATH"
    )})
    env.update(LLMUSAGE_HOME=str(runtime), HOMEDRIVE=home.drive, HOMEPATH=str(home)[2:],
               LLMUSAGE_PRICING_REFRESH="off", TZ="UTC")
    process = subprocess.Popen(
        [binary, "serve", "--port", "0", "--no-open"], cwd=root, env=env,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )
    try:
        url = next(match[0].decode() for line in process.stdout if (match := re.search(rb"http://127\.0\.0\.1:\d+", line)))
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(channel="msedge", headless=True)
            page = browser.new_page(viewport={"width": 390, "height": 844})
            polls = []

            def interrupt_first(route):
                polls.append(route.request.url)
                if len(polls) == 1:
                    route.fulfill(status=503, content_type="application/json",
                                  body=json.dumps({"error": {"message": "Synthetic status interruption"}}))
                else:
                    route.continue_()

            page.route(re.compile(r"/api/jobs/[^/]+$"), interrupt_first)
            page.goto(url + "/?source=codex")
            center = page.locator("#sync-command-center")
            action = center.locator('[data-sync-command-center-action="sync"]')
            expect(action).to_be_enabled()
            assert action.bounding_box()["height"] >= 44
            connection = sqlite3.connect(runtime / "llmusage.db")
            try:
                connection.execute("BEGIN IMMEDIATE")
                action.click()
                expect(center.get_by_role("alert")).to_contain_text("Synthetic status interruption")
                assert action.bounding_box()["height"] >= 44
                with page.expect_response(re.compile(r"/api/jobs/[^/]+/cancel$")) as response:
                    action.press("Enter")
                assert response.value.ok
                expect(center.locator("summary")).to_be_focused()
                page.keyboard.press("Tab")
                away = page.locator(":focus").element_handle()
                assert away and away.evaluate("el => !el.closest('#sync-command-center')")
            finally:
                connection.rollback()
                connection.close()
            expect(center.locator('[data-state="cancelled"]')).to_be_visible(timeout=15000)
            expect(action).to_be_enabled()
            expect(center.get_by_role("alert")).to_have_count(0)
            assert away.evaluate("el => el === document.activeElement")
            assert len(polls) >= 2 and len(set(polls)) == 1, polls
            print(f"Recovered after the first of {len(polls)} polls; cancellation is terminal and sync is enabled.")
            page.close()
            for cancel in (False, True):
                check_late_job(browser, url, runtime, cancel)
            check_superseded_poll(browser, url, runtime)
            browser.close()
    finally:
        process.terminate()
        process.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(str(Path(sys.argv[1]).resolve()), Path(directory))
