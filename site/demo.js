// The captions link directly to the images without scripting.
const screenLink = document.querySelector(".screen");
const screenshot = screenLink.querySelector("img");
const choices = document.querySelectorAll("#screenshots figcaption a");
choices[0].dataset.alt = screenshot.alt;
choices[0].setAttribute("aria-current", "true");
for (const choice of choices) {
  choice.addEventListener("click", event => {
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    screenshot.alt = choice.dataset.alt;
    screenLink.href = screenshot.src = choice.href;
    for (const link of choices) link.removeAttribute("aria-current");
    choice.setAttribute("aria-current", "true");
  });
}

const demo = document.getElementById("demo");
document.querySelector('a[href="#how"]').addEventListener("click", () => {
  demo.play().catch(() => { /* Native controls remain available. */ });
});
