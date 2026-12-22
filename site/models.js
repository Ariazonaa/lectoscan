// Build the replacement off-screen so failed requests leave the static content intact.
const rows = document.getElementById("model-rows");
const list = document.getElementById("model-list");
const labels = document.documentElement.lang === "de" ?
  { tested: "Getestet", untested: "Noch nicht getestet", planned: "Geplant", later: "Nicht unterstützt" } :
  { tested: "Tested", untested: "Not tested yet", planned: "Planned", later: "Not supported" };

function render(model) {
  const supported = model.status === "supported";
  const tested = supported && model.tested !== false;
  const label = supported ? (tested ? labels.tested : labels.untested) :
    (model.status === "planned" ? labels.planned : labels.later);
  const item = document.createElement(rows ? "tr" : "li");
  if (rows) {
    const name = document.createElement("th");
    name.scope = "row";
    name.textContent = model.model;
    item.append(name);
    item.insertCell().textContent = label;
    item.insertCell().textContent = model.dialect;
    item.insertCell().textContent = model.note;
  } else {
    item.append("ScanSnap " + model.model, document.createElement("span"));
    item.lastChild.textContent = label;
  }
  if (tested) item.children[rows ? 1 : 0].className = "tested";
  return item;
}

// Next to this script, also when a page in a subfolder such as de/ loads it.
if (location.protocol !== "file:") fetch(new URL("models.json", document.currentScript.src))
  .then(response => response.ok ? response.json() : null)
  .then(models => {
    if (!Array.isArray(models)) return;
    const entries = rows ? models : models.filter(model => model.status === "supported");
    if (entries.length) (rows || list).replaceChildren(...entries.map(render));
  })
  .catch(() => { /* The HTML includes the same model data. */ });
