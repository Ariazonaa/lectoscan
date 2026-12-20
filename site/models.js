// Keep the full HTML table for offline readers and file:// previews.
if (location.protocol !== "file:") fetch("models.json")
  .then(response => response.ok ? response.json() : null)
  .then(models => {
    if (!Array.isArray(models) || !models.length) return;
    const labels = { supported: "Tested", planned: "Planned", later: "Not supported" };
    const rows = models.map(model => {
      const row = document.createElement("tr");
      const heading = document.createElement("th");
      heading.scope = "row";
      heading.textContent = model.model;
      row.append(heading);
      const status = row.insertCell();
      status.textContent = model.status === "supported" && model.tested === false ? "Not tested yet" : labels[model.status];
      row.insertCell().textContent = model.dialect;
      row.insertCell().textContent = model.note;
      return row;
    });
    document.getElementById("model-rows").replaceChildren(...rows);
  })
  .catch(() => { /* The HTML includes all models. */ });
