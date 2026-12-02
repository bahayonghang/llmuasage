"""Run the real job in an empty temporary home, replacing only its first status response."""

import json
import os
import re
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

from playwright.sync_api import expect, sync_playwright


def check(binary, root):
    home = root / "empty-user"
    home.mkdir()
    runtime = root / "usage"
    env = {key: os.environ[key] for key in ("SystemRoot", "WINDIR", "SystemDrive", "COMSPEC", "PATHEXT") if key in os.environ}
    env.update({key: str(home) for key in (
        "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "TMP", "TEMP", "PATH"
    )})
    env.update(LLMUSAGE_HOME=str(runtime), HOMEDRIVE=home.drive, HOMEPATH=str(home)[2:], TZ="UTC")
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
            finally:
                connection.rollback()
                connection.close()
            expect(center.locator('[data-state="cancelled"]')).to_be_visible(timeout=15000)
            expect(action).to_be_enabled()
            expect(center.get_by_role("alert")).to_have_count(0)
            assert len(polls) >= 2 and len(set(polls)) == 1, polls
            print(f"Recovered after the first of {len(polls)} polls; cancellation is terminal and sync is enabled.")
            browser.close()
    finally:
        process.terminate()
        process.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(str(Path(sys.argv[1]).resolve()), Path(directory))
