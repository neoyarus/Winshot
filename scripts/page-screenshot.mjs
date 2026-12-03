// Dev helper for scripts/make-readme-images.ps1: screenshots a page in headless Chrome or Edge through the DevTools
// protocol (no npm packages; Node 22+ for the built-in WebSocket), optionally running a script in the page first.
//   node page-screenshot.mjs --browser <exe> --url <url> --width 1100 --height 620 --out <png>
//        [--user-agent <ua>] [--script <file.js>] [--print <expression>]
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const args = Object.fromEntries(process.argv.slice(2).reduce((pairs, value, i, all) =>
    (i % 2 === 0 ? [...pairs, [value.replace(/^--/, ""), all[i + 1]]] : pairs), []));
const width = Number(args.width ?? 1100), height = Number(args.height ?? 620);
const profile = mkdtempSync(join(tmpdir(), "winshot-page-"));
const port = 9300 + Math.floor(Math.random() * 500);
const chrome = spawn(args.browser, [
    "--headless=new", "--disable-gpu", "--hide-scrollbars", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`,
    "--lang=en-US", "--force-dark-mode", "--blink-settings=preferredColorScheme=0", "--no-first-run", "about:blank"
], { stdio: "ignore" });

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
try {
    let target;
    for (let i = 0; i < 100 && !target; i++) {
        await sleep(100);
        target = await fetch(`http://127.0.0.1:${port}/json/list`).then(r => r.json())
            .then(list => list.find(t => t.type === "page")).catch(() => undefined);
    }
    if (!target) throw new Error("The browser did not start.");

    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
    let nextId = 0;
    const pending = new Map(), listeners = [];
    socket.onmessage = event => {
        const message = JSON.parse(event.data);
        if (message.id && pending.has(message.id)) {
            const { resolve, reject } = pending.get(message.id);
            pending.delete(message.id);
            message.error ? reject(new Error(message.error.message)) : resolve(message.result);
        } else listeners.forEach(listen => listen(message));
    };
    const send = (method, params = {}) => new Promise((resolve, reject) => {
        const id = ++nextId;
        pending.set(id, { resolve, reject });
        socket.send(JSON.stringify({ id, method, params }));
    });
    const evaluate = async expression => {
        const result = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
        if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? "Page script failed.");
        return result.result.value;
    };

    await send("Page.enable");
    await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 2, mobile: false });
    await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
    if (args["user-agent"]) await send("Emulation.setUserAgentOverride", { userAgent: args["user-agent"], acceptLanguage: "en-US" });
    const load = async action => {
        const loaded = new Promise(resolve => {
            const listen = m => { if (m.method === "Page.loadEventFired") { listeners.splice(listeners.indexOf(listen), 1); resolve(); } };
            listeners.push(listen);
        });
        await action();
        await loaded;
        await sleep(1500);
    };
    await load(() => send("Page.navigate", { url: args.url }));
    if (args.script) {
        const result = await evaluate(readFileSync(args.script, "utf8"));
        if (result) console.log(result);
    }
    if (args.print) console.log(await evaluate(args.print));
    await sleep(500);
    const shot = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(args.out, Buffer.from(shot.data, "base64"));
    socket.close();
} finally {
    chrome.kill();
    await sleep(300);
    try { rmSync(profile, { recursive: true, force: true }); } catch { }
}
