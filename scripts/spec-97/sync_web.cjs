// Only launch an isolated browser on this fixture's loopback dashboard.
const assert = require("node:assert/strict");
const path = require("node:path");
const { chromium } = require("playwright");

async function main() {
    const origin = process.argv[2];
    assert.match(origin, /^http:\/\/127\.0\.0\.1:\d+$/);
    const env = process.env;
    assert.equal(env.LLMUSAGE_HOME, path.join(env.HOME, ".llmusage"));
    assert.equal(env.USERPROFILE, env.HOME);
    assert.equal(env.TEMP, path.join(env.HOME, "tmp"));
    const browser = await chromium.launch({
        channel: "msedge", headless: true, args: [
            "--disable-background-networking", "--disable-component-update", "--disable-sync",
            "--proxy-server=http://127.0.0.1:9", "--proxy-bypass-list=127.0.0.1",
            "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
        ]
    });
    try {
        const context = await browser.newContext({ serviceWorkers: "block", locale: "en-US", timezoneId: "UTC" });
        await context.route("**/*", route => new URL(route.request().url()).origin === origin
            ? route.continue() : route.abort());
        const page = await context.newPage();
        page.setDefaultTimeout(12000);
        const filters = {source: "codex", model: "no-report-hits"};
        const [report] = await Promise.all([
            page.waitForResponse(response => {
                const url = new URL(response.url());
                return url.pathname.startsWith("/api/") && Object.entries(filters).every(
                    ([key, value]) => url.searchParams.get(key) === value);
            }),
            page.goto(origin + "/?range=rolling24h&source=codex&model=no-report-hits&timezone=UTC#overview"),
        ]);
        assert(report.ok());
        const selected = page.locator('[data-range-preset="rolling24h"][aria-pressed="true"]');
        await selected.first().waitFor({state: "attached"});
        const [post] = await Promise.all([
            page.waitForResponse(response => response.url() === origin + "/api/jobs" && response.request().method() === "POST"),
            page.locator("#btn-sync").click(),
        ]);
        assert(post.ok());
        assert.deepEqual(post.request().postDataJSON(), {});
        const {job_id} = await post.json();
        assert(job_id);
        console.log(JSON.stringify({browser: browser.version(), filters, report: new URL(report.url()).pathname,
            control: "#btn-sync", range: "rolling24h", post: post.request().postDataJSON(), job_id}));
    } finally {
        await browser.close();
    }
}

main().catch(error => {
    console.error(error.message);
    process.exitCode = 1;
});
