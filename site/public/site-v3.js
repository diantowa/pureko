"use strict";

const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

/* ---- copy buttons: the label changes on the click, before the clipboard answers --------------- */

for (const button of document.querySelectorAll("[data-copy]")) {
  const label = button.querySelector(".label");
  const source = document.getElementById(button.dataset.copy);
  if (!label || !source) continue;
  let timer;
  button.addEventListener("click", () => {
    clearTimeout(timer);
    label.textContent = "Copied";
    navigator.clipboard.writeText(source.textContent.trim()).catch(() => { label.textContent = "Copy failed"; });
    timer = setTimeout(() => { label.textContent = "Copy"; }, 1600);
  });
}

/* ---- the demo -------------------------------------------------------------------------------- */

const MODES = ["dev", "junk", "uninstall", "diy"];
const screen = document.getElementById("screen");
const tabs = [...document.querySelectorAll('[role="tab"]')];

if (screen && tabs.length) {
  const frames = new Map([...screen.querySelectorAll(".frame")].map((f) => [f.dataset.frame, f]));
  let view = "menu";
  let cursor = 0;
  let intro = null; // the pleco, while it plays: { timers }

  const stopIntro = () => {
    if (!intro) return false;
    intro.timers.forEach(clearTimeout);
    intro = null;
    return true;
  };
  const show = () => {
    stopIntro();
    const name = view === "menu" ? `menu-${cursor}` : view;
    for (const [key, frame] of frames) frame.hidden = key !== name;
    for (const tab of tabs) {
      const on = tab.dataset.tab === view;
      tab.setAttribute("aria-selected", String(on));
      tab.tabIndex = on ? 0 : -1;
    }
    screen.setAttribute("aria-labelledby", `tab-${view}`);
  };
  const open = (mode) => {
    view = mode;
    if (MODES.includes(mode)) cursor = MODES.indexOf(mode);
    show();
  };

  tabs.forEach((tab, n) => {
    tab.addEventListener("click", () => open(tab.dataset.tab));
    tab.addEventListener("keydown", (e) => {
      const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      const next = tabs[(n + step + tabs.length) % tabs.length];
      next.focus();
      open(next.dataset.tab);
    });
  });

  screen.addEventListener("click", (e) => {
    if (intro) return void show();
    const line = e.target.closest("[data-go]");
    if (line && view === "menu") open(MODES[Number(line.dataset.go)]);
  });

  screen.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (intro) return void (e.preventDefault(), show()); // like pureko: any key skips it, and is spent
    const key = e.key;
    if (view === "menu") {
      if (key === "ArrowUp" || key === "k") cursor = Math.max(0, cursor - 1);
      else if (key === "ArrowDown" || key === "j") cursor = Math.min(MODES.length - 1, cursor + 1);
      else if (key >= "1" && key <= "4") return void (e.preventDefault(), open(MODES[Number(key) - 1]));
      else if (key === "Enter" || key === "ArrowRight" || key === "l") return void (e.preventDefault(), open(MODES[cursor]));
      else return;
      e.preventDefault();
      show();
    } else if (["q", "Escape", "ArrowLeft", "Backspace", "h"].includes(key)) {
      e.preventDefault();
      open("menu");
    }
  });

  /* The intro, at pureko's pace: 80 ms a tick. Six to surface, the mouth opens, gulps and opens
     again, the name comes in on the eighth, and the menu takes over. */
  const pleco = frames.get("intro");
  const face = pleco?.querySelector(".face");
  const TICK = 80;
  const CHOMP = ["half", "open", "half", "shut", "half", "open"];
  const playIntro = () => {
    if (!pleco || !face || view !== "menu" || pleco.hidden) return;
    const timers = [];
    intro = { timers };
    const at = (tick, fn) => timers.push(setTimeout(fn, tick * TICK));
    if (calm) {
      face.dataset.m = "open";
      pleco.classList.add("risen", "named");
      return at(24, show);
    }
    pleco.getBoundingClientRect(); // lay out the start, below the screen, before it moves
    requestAnimationFrame(() => pleco.classList.add("risen"));
    CHOMP.forEach((m, n) => at(7 + n, () => { face.dataset.m = m; }));
    at(8, () => pleco.classList.add("named"));
    at(30, show); // pureko moves on at 18; the page holds it longer, to be looked at
  };

  const start = scan();
  if (pleco && face) {
    for (const [key, frame] of frames) frame.hidden = key !== "intro";
    face.dataset.m = "shut";
  }
  whenSeen(document.querySelector(".stage"), () => {
    start?.();
    playIntro();
  });
}

/* Runs `go` once, when `el` is well inside the viewport and done with its own entrance (at once
   without an observer). */
function whenSeen(el, go) {
  if (!el || !("IntersectionObserver" in window)) return go();
  const seen = new IntersectionObserver((entries) => {
    if (!entries.some((e) => e.isIntersecting)) return;
    seen.disconnect();
    const entrance = el.getAnimations?.() ?? [];
    Promise.allSettled(entrance.map((a) => a.finished)).then(() => setTimeout(go, 200));
  }, { threshold: 0.35 });
  seen.observe(el);
}

/* While pureko looks, each line of its menu shows a spinner, then the size found so far, then the
   total. The demo plays that once, from what index.html shows as the result: scan() readies the
   fields and returns the function that starts it. */
function scan() {
  const SPIN = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
  const fields = [...document.querySelectorAll("[data-scan]")];
  const free = document.querySelector("[data-free]");
  const plus = document.querySelector("[data-plus]");
  const gain = document.querySelector("[data-gain]");
  if (calm || !fields.length) return;

  const human = (gb) => (gb < 1 ? `${(gb * 1000).toFixed(1)} MB` : `${gb.toFixed(1)} GB`);
  const put = (el, text, cls) => {
    el.className = cls;
    const nodes = [];
    let run = "";
    for (const c of text.padStart(20)) {
      if (c.charCodeAt(0) < 128) { run += c; continue; }
      if (run) nodes.push(document.createTextNode(run)), (run = "");
      const box = document.createElement("i");
      box.textContent = c;
      nodes.push(box);
    }
    if (run) nodes.push(document.createTextNode(run));
    el.replaceChildren(...nodes);
  };

  const plan = {
    dev: { found: 300, done: 1500, total: 6.8, tail: "" },
    junk: { found: 700, done: 2600, total: 4.0, tail: " + Trash" },
  };
  const final = new Map(fields.map((f) => [f, f.textContent.trim()]));
  if (gain) gain.style.width = "0%";
  if (plus) plus.textContent = "+0.0 GB";

  let start = 0;
  let tick = 0;
  let timer = 0;
  const step = () => {
    const t = performance.now() - start;
    const spin = SPIN[tick++ % SPIN.length];
    let busy = false;
    for (const f of fields) {
      const p = plan[f.dataset.scan];
      if (!p) continue;
      if (t < p.found) put(f, `${spin} looking`, "c"), (busy = true);
      else if (t < p.done) {
        const k = (t - p.found) / (p.done - p.found);
        put(f, `${spin} ${human(p.total * (1 - (1 - k) ** 2))}`, "c");
        busy = true;
      } else put(f, final.get(f), "b");
    }
    if (!busy) {
      clearInterval(timer);
      settle();
    }
  };
  const settle = () => {
    if (!free) return;
    const from = 38.4;
    const by = 10.8;
    if (gain) gain.style.width = "22%";
    const t0 = performance.now();
    const count = (now) => {
      const k = Math.min(1, (now - t0) / 1100);
      const e = 1 - (1 - k) ** 3;
      free.textContent = (from + by * e).toFixed(1);
      if (plus) plus.textContent = `+${(by * e).toFixed(1)} GB`;
      if (k < 1) requestAnimationFrame(count);
    };
    requestAnimationFrame(count);
  };

  for (const f of fields) put(f, `${SPIN[0]} looking`, "c");
  return () => {
    start = performance.now();
    timer = setInterval(step, 80);
  };
}

/* ---- reveals --------------------------------------------------------------------------------- */

const reveal = [...document.querySelectorAll(".rv")];
if (!calm && "IntersectionObserver" in window) {
  for (const section of document.querySelectorAll("section")) {
    section.querySelectorAll(".rv").forEach((el, n) => el.style.setProperty("--d", `${Math.min(n, 5) * 70}ms`));
  }
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      e.target.classList.add("in");
      io.unobserve(e.target);
    }
  }, { rootMargin: "0px 0px -8% 0px", threshold: 0.12 });
  for (const el of reveal) io.observe(el);
} else {
  for (const el of reveal) el.classList.add("in");
}

/* ---- the statement lights up word by word as it scrolls past ---------------------------------- */

const said = document.querySelector("[data-words]");
if (said && !calm) {
  const walk = (node) => {
    for (const child of [...node.childNodes]) {
      if (child.nodeType !== Node.TEXT_NODE) { walk(child); continue; }
      const parts = child.textContent.split(/(\s+)/);
      const bits = parts.map((part) => {
        if (!part.trim()) return document.createTextNode(part);
        const w = document.createElement("span");
        w.className = "w";
        w.textContent = part;
        return w;
      });
      child.replaceWith(...bits);
    }
  };
  walk(said);
  said.classList.add("words");
  const words = [...said.querySelectorAll(".w")];
  let lit = -1;
  let queued = false;
  const update = () => {
    queued = false;
    const r = said.getBoundingClientRect();
    const vh = innerHeight;
    const k = Math.min(1, Math.max(0, (vh * 0.82 - r.top) / (r.height + vh * 0.3)));
    const n = Math.round(k * words.length);
    if (n === lit) return;
    lit = n;
    words.forEach((w, i) => w.classList.toggle("lit", i < n));
  };
  addEventListener("scroll", () => { if (!queued) (queued = true), requestAnimationFrame(update); }, { passive: true });
  addEventListener("resize", update);
  update();
}

/* ---- the terminals type themselves when they come into view ----------------------------------- */

const typed = [...document.querySelectorAll("[data-type]")];
if (!calm && "IntersectionObserver" in window) {
  const play = async (term) => {
    for (const line of term.querySelectorAll(".t-l")) {
      const cmd = line.querySelector(".t-c");
      line.classList.add("on");
      if (!cmd) {
        await wait(line.textContent.trim() ? 55 : 35);
        continue;
      }
      line.classList.add("typing");
      line.style.setProperty("--n", "0");
      await wait(380);
      const length = cmd.textContent.length;
      for (let n = 1; n <= length; n++) {
        line.style.setProperty("--n", String(n));
        await wait(14 + Math.random() * 26);
      }
      await wait(240);
      line.classList.remove("typing");
    }
    term.classList.remove("typing");
  };
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (!e.isIntersecting) continue;
      io.unobserve(e.target);
      setTimeout(() => play(e.target), 350);
    }
  }, { threshold: 0.35 });
  for (const term of typed) {
    term.classList.add("typing");
    io.observe(term);
  }
}

/* ---- the last section: junk piles up on the glass, and the pleco keeps eating it -------------- */

const canvas = document.querySelector(".field");
if (canvas) field(canvas);

async function field(canvas) {
  const JUNK = ["node_modules", "target", ".next", "DerivedData", ".turbo", "go-build", "_cacache", ".Trash", "Caches",
    ".svelte-kit", "CoreSimulator", "store", "Logs", "installer.dmg", "DiagnosticReports", "iOS DeviceSupport",
    "registry", ".nuxt", "uv", "Homebrew", "pip", "Yarn", "code_sign_clone", "Crashpad"];
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  try { await document.fonts.load("13px Lilex"); } catch { /* the fallback mono is fine */ }

  let w = 0, h = 0, words = [];
  const layout = () => {
    const dpr = Math.min(devicePixelRatio || 1, 2);
    w = canvas.clientWidth;
    h = canvas.clientHeight;
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.font = "13px Lilex, ui-monospace, Menlo, monospace";
    ctx.textBaseline = "middle";
    words = [];
    const cw = 190, ch = 46;
    for (let y = ch / 2; y < h; y += ch) {
      for (let x = 0; x < w; x += cw) {
        if (Math.random() < 0.42) continue;
        words.push({ text: JUNK[(Math.random() * JUNK.length) | 0], x: x + Math.random() * (cw - 80), y: y + (Math.random() - 0.5) * 12,
          a: 0.07 + Math.random() * 0.11, life: 1, back: 0 });
      }
    }
  };
  layout();

  const draw = (sweep) => {
    ctx.clearRect(0, 0, w, h);
    for (const word of words) {
      if (word.life <= 0.01) continue;
      ctx.fillStyle = `rgba(243, 242, 238, ${word.a * word.life})`;
      ctx.fillText(word.text, word.x - (1 - word.life) * 10, word.y);
    }
    if (sweep === undefined) return;
    const trail = ctx.createLinearGradient(sweep - 160, 0, sweep, 0);
    trail.addColorStop(0, "rgba(242, 90, 44, 0)");
    trail.addColorStop(1, "rgba(242, 90, 44, 0.07)");
    ctx.fillStyle = trail;
    ctx.fillRect(sweep - 160, 0, 160, h);
    ctx.fillStyle = "rgba(242, 90, 44, 0.45)";
    ctx.fillRect(sweep, 0, 1, h);
  };

  if (calm) {
    draw();
    new ResizeObserver(() => { layout(); draw(); }).observe(canvas);
    return;
  }

  const PASS = 7000, REST = 1800;
  let running = false, last = 0, t = 0, frame = 0;
  const loop = (now) => {
    const dt = Math.min(64, now - last);
    last = now;
    t += dt;
    const cycle = t % (PASS + REST);
    const sweep = cycle < PASS ? -40 + (w + 80) * (cycle / PASS) : undefined;
    for (const word of words) {
      if (sweep !== undefined && word.life === 1 && word.x < sweep && word.x > sweep - 40) word.back = 2500 + Math.random() * 5000;
      if (word.back > 0) {
        word.life = Math.max(0, word.life - dt / 220);
        word.back -= dt;
        if (word.back <= 0) word.back = -1;
      } else if (word.back < 0) {
        word.life = Math.min(1, word.life + dt / 1400);
        if (word.life === 1) word.back = 0;
      }
    }
    draw(sweep);
    if (running) frame = requestAnimationFrame(loop);
  };
  const run = (on) => {
    if (on === running) return;
    running = on;
    if (on) {
      last = performance.now();
      frame = requestAnimationFrame(loop);
    } else cancelAnimationFrame(frame);
  };
  let visible = false;
  new IntersectionObserver((entries) => {
    visible = entries.some((e) => e.isIntersecting);
    run(visible && !document.hidden);
  }).observe(canvas);
  document.addEventListener("visibilitychange", () => run(visible && !document.hidden));
  new ResizeObserver(() => { layout(); draw(); }).observe(canvas);
}
