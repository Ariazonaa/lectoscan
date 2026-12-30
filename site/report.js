// Makes an email of the form. Nothing leaves the page: the mail program sends it. Without scripting
// the address below the form remains.
const form = document.getElementById("report");
const done = document.getElementById("report-done");
const state = document.getElementById("report-state");
const text = document.getElementById("report-text");
// longer addresses are cut by some mail programs
const LONGEST = 1900;
const usual = state.firstChild.textContent;
form.hidden = false;

form.addEventListener("submit", event => {
  event.preventDefault();
  const lines = [];
  for (const field of form.querySelectorAll("input, textarea")) {
    const value = field.value.trim();
    if (!value) continue;
    // the question without its hint in small print
    const question = field.labels[0].firstChild.textContent.trim().replace(/[?:]$/, "");
    lines.push(field.tagName === "INPUT" ? `${question}: ${value}` : `\n${question}:\n${value}`);
  }
  text.textContent = lines.join("\n");
  done.hidden = false;
  const subject = `Lectoscan: ${form.querySelector("input").value.trim()}`;
  const link = `mailto:${form.dataset.to}?subject=${encodeURIComponent(subject)}` +
    `&body=${encodeURIComponent(text.textContent.replaceAll("\n", "\r\n"))}`;
  const long = link.length > LONGEST;
  state.firstChild.textContent = long ? `${state.dataset.long} ` : usual;
  location.href = long ? link.slice(0, link.indexOf("&body=")) : link;
  done.scrollIntoView({ block: "nearest" });
});

document.getElementById("report-copy").addEventListener("click", async event => {
  const button = event.currentTarget;
  try {
    await navigator.clipboard.writeText(text.textContent);
    button.textContent = state.dataset.copied;
  } catch {
    // not allowed: marked, so that Ctrl+C takes it
    getSelection().selectAllChildren(text);
  }
});
