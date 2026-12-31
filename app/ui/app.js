const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (s) => document.querySelector(s);
const all = (s) => [...document.querySelectorAll(s)];
const two = (n) => String(n).padStart(2, "0");
const clock = (date) => `${two(date.getHours())}:${two(date.getMinutes())}`;
let state = { interval: 15, enabled: false };

// Les noms viennent de skills tiers : toujours du texte, jamais du HTML.
function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

function status(text, failed = false) {
  $("#last").textContent = text;
  $("#last").classList.toggle("error", failed);
}

/* La tâche planifiée part de minuit : les passages sont les multiples de l'intervalle. */
function tick() {
  const now = new Date();
  const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const step = state.interval * 60000;
  const next = new Date(midnight.getTime() + (Math.floor((now - midnight) / step) + 1) * step);
  $("#at").textContent = state.enabled ? clock(next) : "--:--";
  $("#in").textContent = state.enabled
    ? `Prochain passage, dans ${Math.ceil((next - now) / 60000)} min`
    : "Synchro automatique désactivée";
  // Mêmes instants que la tâche : comptés depuis minuit, y compris pour un intervalle inhabituel.
  const start = new Date(now);
  start.setMinutes(0, 0, 0);
  const marks = [];
  for (let t = midnight.getTime() + Math.ceil((start - midnight) / step) * step; t < start.getTime() + 3600000; t += step) {
    const mark = el("div", { textContent: clock(new Date(t)) });
    if (state.enabled && t === next.getTime()) mark.className = "is-next";
    marks.push(mark);
  }
  if (marks.length > 6) marks.forEach((m) => (m.textContent = m.textContent.slice(3)));
  $("#hour").style.gridTemplateColumns = `repeat(${marks.length}, 1fr)`;
  const dot = el("span", { className: "now" });
  dot.style.left = `${((now.getMinutes() + now.getSeconds() / 60) / 60) * 100}%`;
  $("#hour").replaceChildren(...marks, dot);
}

async function refresh() {
  state = await invoke("overview");
  $("#login").hidden = !!state.repo;
  $("#main").hidden = !state.repo;
  if (!state.repo) return;
  const name = state.repo.replace(/^https:\/\/github\.com\//, "").replace(/\.git$/, "");
  $("#repo").textContent = name;
  $("#enabled").checked = state.enabled;
  $("#mode").value = state.mode;
  const interval = $("#interval");
  if (![...interval.options].some((o) => o.value === String(state.interval))) {
    interval.append(el("option", { value: state.interval, textContent: `${state.interval} minutes` }));
  }
  interval.value = state.interval;
  status(state.last
    ? `Dernier passage à ${clock(new Date(state.last * 1000))}${state.message ? ` : ${state.message}` : ""}`
    : "Pas encore synchronisé.");
  tick();
}

async function loadSkills() {
  const skills = await invoke("skills");
  $("#skills").replaceChildren(...skills.map((skill) =>
    el("label", { className: "row" },
      el("input", { type: "checkbox", value: skill.name, onchange: count }),
      el("b", { textContent: skill.name }),
      el("small", { textContent: skill.source ?? "local, sans source" }))));
  if (!skills.length) $("#skills").append(el("p", { textContent: "Aucun skill installé sur ce PC." }));
  count();
}

const selected = () => all("#skills input:checked").map((box) => box.value);

function count() {
  const n = selected().length;
  $("#count").textContent = `${n} sélectionné${n > 1 ? "s" : ""}`;
  $("#share").disabled = n === 0;
  $("#result").replaceChildren();
}

function lineBlock(line) {
  const button = el("button", { textContent: "Copier" });
  button.onclick = async () => {
    await navigator.clipboard.writeText(line);
    button.textContent = "Copié";
  };
  return el("div", {}, el("pre", { textContent: line }), el("div", { className: "actions" }, el("span"), button));
}

/* Publier rend les fichiers visibles de tous : on les montre, puis on demande confirmation. */
function publishBox(names) {
  const button = el("button", { textContent: "Voir les fichiers" });
  const box = el("div", { className: "warn" },
    el("p", { textContent: `Sans source publique : ${names.join(", ")}. Partager publie ces fichiers, visibles de tous, dans votre dépôt skills-partage. Vérifiez la licence du travail d'autrui.` }));
  button.onclick = () => run(button, "Lecture…", async () => {
    const files = await invoke("share_preview", { names });
    box.append(el("ul", {}, ...files.map((file) => el("li", { textContent: file }))));
    const confirm = el("button", { textContent: `Publier ces ${files.length} fichiers` });
    confirm.onclick = () => run(confirm, "Publication…", async () => {
      const line = await invoke("share_publish", { names });
      box.replaceWith(lineBlock(line));
    });
    button.replaceWith(confirm);
  });
  box.append(el("div", { className: "actions" }, el("span"), button));
  return box;
}

async function run(button, busy, work) {
  const label = button.textContent;
  button.disabled = true;
  button.textContent = busy;
  try {
    await work();
  } catch (error) {
    status(String(error), true);
    if (!$("#login").hidden) $("#login-error").textContent = String(error);
  } finally {
    button.disabled = false;
    button.textContent = label;
  }
}

const sync = () => run($("#sync"), "Synchronisation…", async () => {
  const changes = await invoke("sync_now");
  await refresh();
  await loadSkills();
  status(`Synchronisé à ${clock(new Date())} : ${changes ? `${changes} changement(s).` : "tout est à jour."}`);
});

async function loadDeleted() {
  $("#removed").replaceChildren(el("p", { textContent: "Recherche…" }));
  try {
    const names = await invoke("deleted");
    $("#removed").replaceChildren(...names.map((name) => {
      const button = el("button", { textContent: "Restaurer" });
      button.onclick = () => run(button, "Restauration…", async () => {
        await invoke("restore", { name });
        status(`${name} restauré.`);
        await Promise.all([loadDeleted(), loadSkills()]);
      });
      return el("div", { className: "row" }, el("b", { textContent: name }), button);
    }));
    if (!names.length) $("#removed").append(el("p", { textContent: "Aucun skill supprimé." }));
  } catch (error) {
    $("#removed").replaceChildren(el("p", { className: "error", textContent: String(error) }));
  }
}

$("#sync").onclick = sync;
$("#share").onclick = () => run($("#share"), "Recherche des sources…", async () => {
  const result = await invoke("share_lines", { names: selected() });
  $("#result").replaceChildren(...result.lines.map(lineBlock));
  if (result.local.length) $("#result").append(publishBox(result.local));
});

all("[data-tab]").forEach((tab) => (tab.onclick = () => {
  all("[data-tab]").forEach((t) => {
    t.setAttribute("aria-selected", t === tab);
    $(`#${t.dataset.tab}`).hidden = t !== tab;
  });
  if (tab.dataset.tab === "deleted") loadDeleted();
}));

all("#settings input, #settings select").forEach((field) => (field.onchange = async () => {
  try {
    await invoke("save_settings", {
      mode: $("#mode").value,
      interval: Number($("#interval").value),
      enabled: $("#enabled").checked,
    });
    await refresh();
    status("Réglages enregistrés.");
  } catch (error) {
    await refresh();
    status(String(error), true);
  }
}));

$("#connect").onclick = () => run($("#connect"), "En attente de GitHub…", async () => {
  $("#login-error").textContent = "";
  await invoke("login");
  await start();
});
listen("login-code", ({ payload }) => {
  $("#code").textContent = payload;
  $("#code").hidden = false;
  $("#copy-code").hidden = false;
});
$("#copy-code").onclick = () => navigator.clipboard.writeText($("#code").textContent);
listen("sync-requested", sync);
window.addEventListener("focus", () => state.repo && refresh());

async function start() {
  await refresh();
  if (state.repo) await loadSkills();
}
setInterval(tick, 15000);
start().catch((error) => {
  $("#main").hidden = false;
  status(String(error), true);
});
