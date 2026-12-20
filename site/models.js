// Renders site/models.json (the one list of models, checked against README.md by
// crates/lectoscan-app/tests/site_models.rs) into the table on the models page.
(function () {
  "use strict";

  var body = document.getElementById("model-rows");
  if (!body || !window.fetch) return;

  var LABEL = { supported: "Works", planned: "Planned, help wanted", later: "Later" };
  // a supported model nobody tried on a real device yet
  var UNTESTED = "Supported, untested";
  var ORDER = { supported: 0, planned: 1, later: 2 };

  function cell(cls, text) {
    var td = document.createElement("td");
    td.className = cls;
    td.textContent = text;
    return td;
  }

  fetch("models.json")
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (models) {
      if (!Array.isArray(models) || !models.length) return;
      models = models.slice().sort(function (a, b) {
        return (ORDER[a.status] - ORDER[b.status]) || 0;
      });
      body.textContent = "";
      models.forEach(function (m) {
        var tr = document.createElement("tr");
        tr.appendChild(cell("model", "ScanSnap " + m.model));
        var status = document.createElement("td");
        status.className = "status";
        var badge = document.createElement("span");
        badge.className = "badge " + (LABEL[m.status] ? m.status : "later");
        badge.textContent = m.status === "supported" && m.tested === false
          ? UNTESTED : (LABEL[m.status] || m.status);
        status.appendChild(badge);
        tr.appendChild(status);
        tr.appendChild(cell("dialect", m.dialect));
        tr.appendChild(cell("notes", m.note));
        body.appendChild(tr);
      });
    })
    .catch(function () { /* keep the static rows */ });
})();
