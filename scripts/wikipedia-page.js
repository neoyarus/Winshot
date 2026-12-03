// Run in Wikipedia's "Print Screen" article (night mode) by page-screenshot.mjs before the README capture is taken.
// Keeps it timeless: the normal logo instead of a temporary one (such as the 25th-anniversary logo), and no banners
// or "new feature" dots. Returns where the annotated elements are, in CSS pixels.
(async () => {
    const logo = document.querySelector(".mw-logo");
    if (logo) {
        const icon = logo.querySelector(".mw-logo-icon");
        const wordmark = logo.querySelector(".mw-logo-wordmark");
        const tagline = logo.querySelector(".mw-logo-tagline");
        const swaps = [
            [icon, "/static/images/icons/wikipedia.png", { width: "50px", height: "50px" }],
            [wordmark, "/static/images/mobile/copyright/wikipedia-wordmark-en.svg", { width: "7.5em", height: "1.125em" }],
            [tagline, "/static/images/mobile/copyright/wikipedia-tagline-en.svg", { width: "7.3125em", height: "0.8125em" }],
        ];
        await Promise.all(swaps.filter(([image]) => image).map(([image, src, size]) => new Promise(resolve => {
            image.onload = image.onerror = resolve;
            image.removeAttribute("width");
            image.removeAttribute("height");
            Object.assign(image.style, size);
            image.src = src;
        })));
    }
    for (const element of document.querySelectorAll("#siteNotice, #centralNotice, .cn-banner, .frb, #frb-inline"))
        element.style.display = "none";
    for (const element of document.querySelectorAll(".mw-pulsating-dot")) element.classList.remove("mw-pulsating-dot");
    document.activeElement?.blur();

    const rect = element => {
        if (!element) return "missing";
        const r = element.getBoundingClientRect();
        return [r.left, r.top, r.right, r.bottom].map(Math.round).join(",");
    };
    const kbd = text => [...document.querySelectorAll("#mw-content-text kbd")].find(k => k.textContent.trim() === text);
    const bold = [...document.querySelectorAll("#mw-content-text p b")][0];
    return [
        `logo ${rect(logo)}`,
        `title ${rect(document.querySelector("#firstHeading"))}`,
        `bold ${rect(bold)}`,
        `keyboard ${rect(document.querySelector("#mw-content-text figure img, #mw-content-text .thumb img"))}`,
        `ctrl ${rect(kbd("Ctrl"))}`,
        `prtsc ${rect(kbd("PrtSc"))}`,
        `original ${rect(document.querySelector("#Original_use"))}`,
        `donate ${rect(document.querySelector("#pt-sitesupport-2, #vector-user-links"))}`,
        `lpt1 ${rect([...document.querySelectorAll("#mw-content-text a")].find(a => a.textContent === "port"))}`,
    ].join("\n");
})()
