// The application on a laptop, next to the TV that it controls. It looks like apps/desktop/qml, without the
// settings and the smaller options. Nothing is sent anywhere.
{
  const TVS = [["Living Room", "Apple TV"], ["Bedroom", "TV"], ["Studio", "Mac"]];
  const ASKS = "Bedroom";

  // Widths in units. The laptop, the space next to it and the TV are one desktop, so the film passes behind
  // the frames and stays under the pointer. A unit has its own size on each screen.
  const LAPTOP = 100;
  const TV = 96;
  const FILM = { width: 41, height: 27.06 };
  const HOME = { x: 56.8, y: 20 };
  const ON_TV = { x: 27.5, y: 14 };
  // Higher on a small TV, where the bar is larger
  const ON_SMALL_TV = { x: 27.5, y: 9 };

  const scene = document.getElementById("scene");
  const laptop = document.getElementById("laptop");
  const tv = document.getElementById("tv");
  const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  // Without room for the laptop, the application is shown alone and the film goes to the TV by itself.
  const narrow = matchMedia("(max-width: 1200px)");

  const state = {
    page: "tv", opened: "Living Room", target: "Living Room", phase: "idle", mode: "second", saved: new Set(),
    code: "", typed: "", isWrong: false, film: { ...HOME },
    // The TV is a speaker of the computer from the first picture until it is turned off. The sound moves to a new one.
    isSpeaker: false, isNew: false, sound: "laptop", muted: new Set(),
  };
  let timers = [];
  let grab = null;
  let isTouched = false;

  const clamp = (value, low, high) => Math.min(high, Math.max(low, value));
  const later = (run, ms) => timers.push(setTimeout(run, isCalm ? Math.min(ms, 300) : ms));
  const isShowing = () => state.phase === "showing";
  const isExtended = () => isShowing() && state.mode === "second";
  const isAsking = () => ["code", "checking"].includes(state.phase);

  const POINTER = `<svg class="pointer" viewBox="0 0 13 19"><path d="M1 1v14.5l3.6-3.3 2.4 5.3 2.3-1-2.4-5.2h4.9z"/></svg>`;

  const MODES = { second: "Second screen", this: "This screen", window: "One window" };

  // The icons of Glyph.qml
  const DEVICE = `<rect class="line" x="2.85" y="1.85" width="22.3" height="13.7" rx="2.6"/><rect x="8" y="19.8" width="12" height="1.7" rx=".85"/>`;
  const GLYPHS = {
    "Apple TV": DEVICE,
    "TV": DEVICE,
    "Mac": `<rect class="line" x="4.85" y="2.85" width="18.3" height="12.3" rx="2.6"/><rect x="1" y="18.5" width="26" height="1.8" rx=".9"/>`,
    "second": `<rect class="line" x=".85" y="7.85" width="10.3" height="8.3" rx="2.6"/><rect x="14" y="3" width="14" height="14" rx="3.4"/>`,
    "this": `<rect x="3" y="3" width="22" height="15" rx="3.4"/>`,
    "window": `<rect class="line" x="2.85" y="2.85" width="22.3" height="15.3" rx="2.6"/><rect x="6.5" y="6.5" width="11" height="8" rx="1.7"/>`,
  };
  const glyph = kind => `<svg class="glyph" viewBox="0 0 28 22" aria-hidden="true">${GLYPHS[kind]}</svg>`;
  const sign = path => `<svg viewBox="0 0 28 28" aria-hidden="true"><path d="${path}"/></svg>`;

  // The buttons of the video window are only a picture.
  const WINDOW = `<div class="bar" aria-hidden="true">${["M9 18h10", "M10 10h8v8h-8z", "M10 10l8 8M18 10l-8 8"].map(path => `<i>${sign(path)}</i>`).join("")}</div>${Video.html}`;

  // The application

  const isMine = () => state.phase !== "idle" && state.target === state.opened;

  function status() {
    if (!isMine()) return "Turn on to show";
    return {
      connecting: "Connecting",
      code: "Waiting for the code",
      checking: "Waiting for the code",
      choosing: { second: "Opening the screen", this: "Choose the screen", window: "Choose the window" }[state.mode],
      showing: {
        second: narrow.matches ? "The window is on the TV" : "Drag a window off the right edge",
        this: "Everything here is visible on the TV",
        window: "Only this window is visible on the TV",
      }[state.mode],
    }[state.phase];
  }

  function codeHtml() {
    const line = state.phase === "checking" ? "Checking" : state.isWrong ? "Wrong code. Try again" : `${state.target} is showing it`;
    return `<div class="sheet"><div>
      <button class="round" data-act="cancel" aria-label="Cancel">${sign("M10 10l8 8M18 10l-8 8")}</button>
      <b>Enter the code</b><p class="${state.isWrong ? "bad" : ""}" role="status">${line}</p>
      <label class="code-boxes${state.isWrong ? " wrong" : ""}"><input id="code-field" inputmode="numeric" maxlength="4" autocomplete="off" aria-label="Code on the TV, ${state.code}" value="${state.typed}">
      ${[0, 1, 2, 3].map(i => `<i class="${i === state.typed.length ? "next" : ""}">${state.typed[i] ?? ""}</i>`).join("")}</label></div></div>`;
  }

  const isBusy = () => isMine() && !isShowing();
  const SPINNER = `<svg class="spinner" viewBox="0 0 20 20" aria-hidden="true"><path d="M18 10A8 8 0 1 1 8.6 2.1"/></svg>`;
  const CHECK = `<svg class="check" viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 8.5l3.8 3.8L13.5 4"/></svg>`;

  const PAGES = {
    tvs: () => `
      <div class="head"><strong>Underplay</strong></div>
      <div class="rows tall">${TVS.map(([name, kind]) =>
        `<button data-act="visit" data-id="${name}">${glyph(kind)}<span>${name}<small>${kind}</small></span>${isShowing() && state.target === name ? CHECK : ""}</button>`).join("")}</div>`,
    tv: () => `
      <div class="head">
        <button class="round" data-act="back" aria-label="Other TVs">${sign("M16 9l-5 5 5 5")}</button>
        <strong>${state.opened}</strong>
        <button class="power" data-act="power" role="switch" aria-checked="${isMine()}" aria-label="Show on the TV"></button>
      </div>
      <div class="picture ${state.mode}${isMine() && isShowing() ? " lit" : ""}"><i><u></u></i><i>${isBusy() ? SPINNER : ""}</i></div>
      <p class="status" role="status">${status()}</p>
      <div class="rows" role="group" aria-label="What the TV shows">${Object.entries(MODES).map(([id, title]) =>
        `<button data-act="mode" data-id="${id}" aria-pressed="${state.mode === id}">${glyph(id)}<span>${title}</span>${state.mode === id ? CHECK : ""}</button>`).join("")}</div>`,
  };

  // The bar of the system, only with the sound. It shows where the sound plays. A click moves or mutes it.
  const LOUD = `<svg class="loud" viewBox="0 0 28 28" aria-hidden="true"><path d="M5 11v6h4l6 5V6l-6 5z"/><path class="on" d="M19 10.5a5 5 0 0 1 0 7M22.5 7a10 10 0 0 1 0 14"/><path class="off" d="M19.5 11l6 6M25.5 11l-6 6"/></svg>`;
  function dockHtml() {
    const mute = `<button data-act="mute" aria-label="Mute">${LOUD}</button>`;
    if (!state.isSpeaker) return `${mute}<span>Laptop</span>`;
    const kind = TVS.find(([name]) => name === state.target)[1];
    return mute + [["laptop", "Mac", "Laptop"], ["tv", kind, state.target]].map(([id, icon, name]) =>
      `<button data-act="sound" data-id="${id}"><i></i>${glyph(icon)}<span>${name}</span></button>`).join("");
  }

  // The buttons stay the same while the same TV is on, so that their colours can change slowly.
  function drawDock(dock) {
    const speaker = state.isSpeaker ? state.target : "";
    if (dock.dataset.speaker !== speaker) {
      dock.dataset.speaker = speaker;
      dock.innerHTML = dockHtml();
    }
    const isMuted = state.muted.has(state.sound);
    dock.classList.toggle("muted", isMuted);
    dock.querySelector("[data-act=mute]").setAttribute("aria-pressed", isMuted);
    for (const button of dock.querySelectorAll("[data-act=sound]")) button.setAttribute("aria-pressed", button.dataset.id === state.sound);
  }

  // Moves the background from the speaker that played before to the one that plays now.
  function slide(dock, before) {
    const mark = dock.querySelector("[data-act=sound][aria-pressed=true] i");
    if (!mark || isCalm) return;
    const from = dock.querySelector(`[data-id=${before}]`).getBoundingClientRect();
    const to = mark.getBoundingClientRect();
    mark.animate([{ translate: `${from.left - to.left}px`, width: `${from.width}px` }, { translate: "0px", width: `${to.width}px` }], { duration: 380, easing: "cubic-bezier(.3, .7, .2, 1)" });
  }

  const appHtml = () => PAGES[state.page]() + (isAsking() ? codeHtml() : "");

  // The screens

  laptop.innerHTML = `<div class="desk">
    ${Wallpaper.html("laptop")}
    <div class="app" id="demo" role="group" aria-label="Demo of Underplay"></div>
    <div class="film" tabindex="0" role="group" aria-label="Video window. The arrow keys move it, also onto the TV.">${WINDOW}</div>
    <div class="dock" role="group" aria-label="Sound output"></div>
  </div>`;
  const desk = laptop.firstElementChild;
  const app = document.getElementById("demo");
  const film = desk.querySelector(".film");

  // Elements stay the same between two draws of the TV when only the position of the film changes.
  let drawn = "";
  function drawTv() {
    const view = isShowing() ? state.mode : `${state.phase} ${state.target}`;
    if (view !== drawn) {
      drawn = view;
      tv.className = "screen";
      if (isExtended()) {
        tv.innerHTML = `${Wallpaper.html("tv")}<div class="film">${WINDOW}</div><div class="dock"></div>`;
        tv.classList.add("extra");
      } else if (isShowing() && state.mode === "window") {
        tv.innerHTML = Video.html;
        tv.classList.add("whole");
      } else if (isShowing()) {
        tv.classList.add("mirror");
      } else if (isAsking()) {
        tv.innerHTML = `<div class="asks"><p>AirPlay code</p><b>${state.code}</b></div>`;
      } else {
        tv.innerHTML = `<div class="asks"><p>${state.phase === "idle" ? "" : state.target}</p></div>`;
      }
    }
    if (isShowing() && state.mode === "this") {
      const copy = desk.cloneNode(true);
      copy.inert = true;
      for (const element of copy.querySelectorAll("[id]")) element.removeAttribute("id");
      copy.insertAdjacentHTML("beforeend", POINTER);
      tv.replaceChildren(copy);
    }
  }

  // Where the TV begins on the desktop.
  function edge() {
    const a = laptop.getBoundingClientRect();
    return LAPTOP + Math.max(0, (tv.getBoundingClientRect().left - a.right) / a.width * LAPTOP);
  }
  function onTv() {
    const { x, y } = tv.clientWidth < 400 ? ON_SMALL_TV : ON_TV;
    return { x: edge() + x, y };
  }

  function place() {
    const end = isExtended() ? edge() + TV : LAPTOP;
    state.film.x = clamp(state.film.x, -FILM.width / 3, end - FILM.width / 2);
    state.film.y = clamp(state.film.y, 0, isExtended() ? 44 : 50);
    const { x, y } = state.film;
    film.style.transform = `translate(${x}cqw, ${y}cqw)`;
    if (isExtended()) {
      const scale = 100 / TV;
      tv.querySelector(".film").style.transform = `translate(${(x - edge()) * scale}cqw, ${y * scale}cqw)`;
    } else if (isShowing() && state.mode === "this") {
      tv.querySelector(".film").style.transform = film.style.transform;
    }
  }

  let heard = state.sound;
  function draw() {
    const focused = desk.contains(document.activeElement) ? document.activeElement : null;
    const key = focused && [focused.dataset.act, focused.dataset.id];
    app.innerHTML = appHtml();
    drawDock(desk.querySelector(".dock"));
    drawTv();
    if (isExtended()) {
      drawDock(tv.querySelector(".dock"));
      // The TV is hidden from the keyboard.
      for (const button of tv.querySelectorAll("button")) button.tabIndex = -1;
    }
    if (heard !== state.sound) for (const dock of scene.querySelectorAll(".dock")) slide(dock, heard);
    heard = state.sound;
    Video.show();
    Wallpaper.play(state.muted.has(state.sound) ? null : state.sound, isShowing() && state.mode === "this");
    place();
    scene.dispatchEvent(new CustomEvent("light", { detail: isShowing() }));
    const field = document.getElementById("code-field");
    if (field && isTouched) {
      field.focus({ preventScroll: true });
      field.setSelectionRange(field.value.length, field.value.length);
    } else if (key) {
      const same = [...desk.querySelectorAll("[data-act]")].find(e => e.dataset.act === key[0] && e.dataset.id === key[1]);
      same?.focus({ preventScroll: true });
    }
  }

  function glide(name) {
    scene.classList.add(name);
    setTimeout(() => scene.classList.remove(name), 1700);
  }

  // What happens

  function stop() {
    timers.forEach(clearTimeout);
    timers = [];
  }

  function home() {
    if (state.film.x > LAPTOP - FILM.width) {
      state.film = { ...HOME };
      glide("glides");
    }
  }

  function turnOff() {
    stop();
    Object.assign(state, { phase: "idle", code: "", typed: "", isWrong: false, isSpeaker: false, isNew: false, sound: "laptop" });
    state.muted.delete("tv");
    home();
    draw();
  }

  function turnOn() {
    stop();
    state.phase = "connecting";
    draw();
    later(() => {
      if (state.target !== ASKS || state.saved.has(ASKS)) return open();
      const code = String(1000 + Math.floor(Math.random() * 9000));
      Object.assign(state, { phase: "code", code, typed: "", isWrong: false });
      draw();
    }, 900);
  }

  function open() {
    state.saved.add(state.target);
    state.phase = "choosing";
    if (state.mode !== "second") home();
    draw();
    later(show, 600);
  }

  function show() {
    state.phase = "showing";
    if (!state.isSpeaker) Object.assign(state, { isSpeaker: true, isNew: true });
    if (state.mode === "second" && narrow.matches) state.film = onTv();
    draw();
    // The system plays on a new speaker by itself. Another mode changes nothing.
    if (state.isNew) later(() => ACTS.sound("tv"), 600);
  }

  function enter(text) {
    state.typed = text.replace(/\D/g, "").slice(0, 4);
    state.isWrong = false;
    if (state.typed.length < 4) return draw();
    state.phase = "checking";
    draw();
    later(() => {
      if (state.typed === state.code) {
        Object.assign(state, { code: "", typed: "" });
        return open();
      }
      Object.assign(state, { phase: "code", isWrong: true });
      draw();
      later(() => { state.typed = ""; draw(); }, 600);
    }, 500);
  }

  const ACTS = {
    back() { state.page = "tvs"; draw(); },
    visit(name) { Object.assign(state, { page: "tv", opened: name }); draw(); },
    mode(id) {
      if (id === state.mode) return;
      state.mode = id;
      if (!["showing", "choosing"].includes(state.phase)) return draw();
      stop();
      open();
    },
    power() {
      if (isMine()) return turnOff();
      if (state.phase !== "idle") turnOff();
      state.target = state.opened;
      turnOn();
    },
    cancel() { turnOff(); },
    sound(id) { Object.assign(state, { sound: id, isNew: false }); draw(); },
    mute() {
      if (!state.muted.delete(state.sound)) state.muted.add(state.sound);
      draw();
    },
  };

  function touch() {
    if (isTouched) return;
    isTouched = true;
    // The introduction stops where it is, and a step that had begun continues.
    clearTimeout(intro);
  }

  scene.addEventListener("click", event => {
    const target = event.target.closest("[data-act]");
    if (!target) return;
    touch();
    ACTS[target.dataset.act](target.dataset.id);
  });
  laptop.addEventListener("input", event => { if (event.target.id === "code-field") enter(event.target.value); });
  laptop.addEventListener("keydown", event => { if (event.key === "Escape" && isAsking()) turnOff(); });

  // The film

  // Position on the desktop under a point of the page.
  function locate(event) {
    const a = laptop.getBoundingClientRect();
    const b = tv.getBoundingClientRect();
    const onA = { x: (event.clientX - a.left) / a.width * LAPTOP, y: (event.clientY - a.top) / a.width * LAPTOP };
    if (!isExtended() || event.clientX <= a.right) return onA;
    const onB = { x: edge() + (event.clientX - b.left) / b.width * TV, y: (event.clientY - b.top) / b.width * TV };
    if (event.clientX >= b.left) return onB;
    const part = (event.clientX - a.right) / (b.left - a.right);
    return { x: onA.x, y: onA.y + (onB.y - onA.y) * part };
  }

  scene.addEventListener("pointerdown", event => {
    const held = event.target.closest(".film");
    if (!held || event.button !== 0 || narrow.matches || tv.contains(held) && !isExtended()) return;
    touch();
    const point = locate(event);
    grab = { x: point.x - state.film.x, y: point.y - state.film.y };
    scene.classList.remove("glides", "travels");
    scene.classList.add("drags");
    scene.setPointerCapture(event.pointerId);
  });
  scene.addEventListener("pointermove", event => {
    const point = locate(event);
    if (grab) {
      state.film = { x: point.x - grab.x, y: point.y - grab.y };
      place();
    }
    const pointer = tv.querySelector(".pointer");
    if (!pointer) return;
    pointer.style.opacity = grab || laptop.contains(event.target) ? 1 : 0;
    pointer.style.transform = `translate(${point.x}cqw, ${point.y}cqw)`;
  });
  for (const name of ["pointerup", "pointercancel"]) {
    scene.addEventListener(name, () => {
      grab = null;
      scene.classList.remove("drags");
    });
  }

  addEventListener("resize", () => {
    // Without the laptop, nobody can move the film, so it stays at its place on the TV.
    if (narrow.matches && isExtended()) state.film = onTv();
    place();
  });
  narrow.addEventListener("change", draw);
  film.addEventListener("keydown", event => {
    const step = { ArrowLeft: [-8, 0], ArrowRight: [8, 0], ArrowUp: [0, -5], ArrowDown: [0, 5] }[event.key];
    if (!step) return;
    event.preventDefault();
    touch();
    state.film = { x: state.film.x + step[0], y: state.film.y + step[1] };
    place();
  });

  // Turns the TV on and moves the film once, unless the visitor is faster.
  let intro = setTimeout(() => {
    turnOn();
    intro = setTimeout(() => {
      if (!isExtended() || narrow.matches) return;
      glide("travels");
      state.film = onTv();
      place();
    }, isCalm ? 700 : 2300);
  }, isCalm ? 0 : 900);

  draw();
}
