"""Exercise the live dashboard using the April 1–4 UTC synthetic overview fixture."""

import argparse

from playwright.sync_api import expect, sync_playwright


def luminance(rgb):
    channels = [int(value) / 255 for value in rgb.removeprefix("rgb(").removesuffix(")").split(",")]
    linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
    return sum(c * weight for c, weight in zip(linear, (0.2126, 0.7152, 0.0722)))


def check_selected_hover(page):
    selected = page.locator('[data-range-preset="1d"][aria-pressed="true"]')
    for _ in range(2):
        selected.hover()
        colors = selected.evaluate("e => [getComputedStyle(e).color, getComputedStyle(e).backgroundColor]")
        low, high = sorted(map(luminance, colors))
        ratio = (high + 0.05) / (low + 0.05)
        theme = page.locator("html").get_attribute("data-theme")
        print(f"selected preset on hover, {theme}: {ratio:.2f}:1")
        assert ratio >= 4.5, (theme, colors, ratio)
        page.locator("#toggle-theme").click()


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
            check_selected_hover(page)

            since.fill("0099-01-01")
            since.press("ArrowDown")
            expect(page.get_by_role("button", name="0099-01-01", exact=True)).to_be_focused()
            for direction, day in [(1, "0099-02-01"), (-1, "0099-01-01")]:
                nav = page.locator(f'[data-date-nav="{direction}"]')
                nav.click()
                expect(nav).to_be_focused()
                expect(page.get_by_role("button", name=day, exact=True)).to_be_visible()
            press("Escape")
            expect(since).to_be_focused()
        finally:
            browser.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", help="Loopback dashboard serving a copy of the overview fixture")
    parser.add_argument("--channel", default="msedge", help="Installed Chromium browser channel")
    args = parser.parse_args()
    check(args.url, args.channel)
