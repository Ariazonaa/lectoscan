// Build the replacement off-screen so failed requests leave the static content intact.
const rows = document.getElementById("model-rows");
const list = document.getElementById("model-list");

function render(model) {
  const supported = model.status === "supported";
  const tested = supported && model.tested !== false;
  const label = supported ? (tested ? "Tested" : "Not tested yet") :
    (model.status === "planned" ? "Planned" : "Not supported");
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

if (location.protocol !== "file:") fetch("models.json")
  .then(response => response.ok ? response.json() : null)
  .then(models => {
    if (!Array.isArray(models)) return;
    const entries = rows ? models : models.filter(model => model.status === "supported");
    if (entries.length) (rows || list).replaceChildren(...entries.map(render));
  })
  .catch(() => { /* The HTML includes the same model data. */ });
