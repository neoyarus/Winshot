// Run in google.com by page-screenshot.mjs before the README capture is taken. Keeps the page timeless and like
// macshot's preview: a Doodle becomes the plain logo, and Google's AI tools line moves up under the buttons.
(async () => {
    const doodle = document.querySelector("#hplogo");
    if (doodle) {
        // The Doodle's slot (with its share buttons); the search box below keeps its position.
        const slot = doodle.closest("picture")?.parentElement ?? doodle.parentElement;
        const logo = document.createElement("img");
        logo.alt = "Google";
        logo.width = 272;
        logo.height = 92;
        logo.src = "/images/branding/googlelogo/2x/googlelogo_light_color_272x92dp.png";
        slot.replaceChildren(logo);
        Object.assign(slot.style, { display: "flex", alignItems: "flex-end", justifyContent: "center", paddingBottom: "4px" });
        await new Promise(resolve => { logo.onload = logo.onerror = resolve; });
    }

    // Some loads show a "Search" placeholder in the box; keep it empty like macshot's preview.
    document.activeElement?.blur();
    for (const field of document.querySelectorAll("textarea, input[type=text], input[type=search]")) field.placeholder = "";
    for (const element of document.querySelectorAll("form *"))
        if (element.children.length === 0 && element.textContent.trim() === "Search") element.style.visibility = "hidden";

    // Move Google's promo line ("Build, create, and do more with AI tools from Google") up under the buttons, where
    // macshot's preview has its "Google offered in" line, and mark the words the capture blurs.
    // The suggestions dropdown holds a hidden copy of the buttons; use the visible pair.
    const lucky = [...document.querySelectorAll('input[name="btnI"]')].find(input => input.getClientRects().length > 0);
    const buttons = lucky.closest("center") ?? lucky.parentElement;
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    let textNode;
    while ((textNode = walker.nextNode()) && !/do more with AI tools/.test(textNode.data)) { }
    if (!textNode) throw new Error("Google's AI tools line is missing.");
    const promo = textNode.parentElement.closest("div") ?? textNode.parentElement;
    const shift = buttons.getBoundingClientRect().bottom + 36 - promo.getBoundingClientRect().top;
    promo.style.transform = `translateY(${shift}px)`;

    const start = textNode.data.indexOf("do more with AI tools");
    const blurred = textNode.splitText(start);
    blurred.splitText("do more with AI tools".length);
    const span = document.createElement("span");
    span.id = "winshot-blurred";
    blurred.replaceWith(span);
    span.append(blurred);

    const box = element => {
        const r = element.getBoundingClientRect();
        return [r.left, r.top, r.right, r.bottom].map(Math.round).join(",");
    };
    return `line ${box(promo.querySelector("#winshot-blurred").parentElement)} blurred ${box(span)}`;
})()
