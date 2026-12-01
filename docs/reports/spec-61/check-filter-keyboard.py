"""Exercise the live dashboard using the April 1–4 UTC synthetic overview fixture."""

import argparse

from playwright.sync_api import expect, sync_playwright


def check(url, channel):
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(channel=channel, headless=True)
        try:
            page = browser.new_page(timezone_id="UTC", viewport={"width": 390, "height": 844})
            page.add_init_script("localStorage.setItem('llmusage:locale', 'en')")
            page.goto(url.rstrip("/") + "/?since=2026-04-01&until=2026-04-04&timezone=UTC")
            total = page.locator("#overview-total")
            since = page.locator("#filter-since")
            until = page.locator("#filter-until")
            press = page.keyboard.press
            expect(total).to_have_text("2,201")

            # A pointer user can start typing without moving focus out of the picker.
            since.click()
            press("ControlOrMeta+a")
            page.keyboard.type("2026-03-31")
            press("Tab")
            expect(until).to_be_focused()
            expect(since).to_have_value("2026-03-31")
            expect(page.get_by_role("dialog")).to_have_count(0)

            # Move through the month boundary and accept the date with the keyboard.
            press("Shift+Tab")
            press("ArrowDown")
            expect(page.get_by_role("button", name="2026-03-31", exact=True)).to_be_focused()
            press("ArrowRight")
            press("ArrowRight")
            press("Enter")
            expect(since).to_be_focused()
            expect(since).to_have_value("2026-04-02")
            press("Enter")
            expect(page.get_by_role("button", name="2026-04-02", pressed=True)).to_be_focused()
            press("Escape")
            expect(since).to_be_focused()
            press("Tab")
            press("Tab")
            expect(page.locator("#filters-apply")).to_be_focused()
            press("Enter")
            expect(total).to_have_text("1,657")
            expect(page.locator("#overview-period")).to_have_text("2026-04-02 – 2026-04-04")

            press("Tab")
            expect(page.locator("#filters-reset")).to_be_focused()
            press("Enter")
            expect(since).to_have_value("")
            expect(until).to_have_value("")
            expect(page.locator('[data-range-preset="1d"]')).to_have_attribute("aria-pressed", "true")
        finally:
            browser.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", help="Loopback dashboard serving a copy of the overview fixture")
    parser.add_argument("--channel", default="msedge", help="Installed Chromium browser channel")
    args = parser.parse_args()
    check(args.url, args.channel)
