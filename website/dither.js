// Square ordered dithering: the light on the wall behind the TV and in the last section, the stripe below the TV,
// and the wallpaper of both screens. `graph.js` uses `Dither` too.
{
  const CELL = 8;
  const ORDER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
  const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;

  // Returns whether the square at x, y is filled when `density` of all squares are, from 0 to 1.
  const isFilled = (x, y, density) => density > (ORDER[(y & 3) * 4 + (x & 3)] + 0.5) / 16;

  // Picks one of `colours` for a square, where 0 is the first and 1 the last.
  function pick(colours, x, y, value) {
    const level = Math.min(0.999, Math.max(0, value)) * (colours.length - 1);
    return colours[Math.floor(level) + (isFilled(x, y, level % 1) ? 1 : 0)];
  }

  // Paints one pixel per square. `colour` returns "" for a transparent one.
  function paint(canvas, width, height, colour) {
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d");
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const fill = colour(x, y);
        if (!fill) continue;
        context.fillStyle = fill;
        context.fillRect(x, y, 1, 1);
      }
    }
    return canvas;
  }

  window.Dither = { isFilled, pick };

  // Light on a wall

  function cover(canvas) {
    const around = canvas.parentElement.getBoundingClientRect();
    const width = Math.ceil(around.width / CELL);
    const height = Math.ceil(around.height / CELL);
    canvas.style.width = `${width * CELL}px`;
    canvas.style.height = `${height * CELL}px`;
    return { around, width, height };
  }

  const room = document.getElementById("top");
  const wall = document.getElementById("wall");
  const panel = document.querySelector(".panel");
  const LIGHT = ["", "#1f64ca", "#2469cf", "#2a6fd6"];
  let light = 0;
  let target = 0;
  let frame = 0;

  function drawWall() {
    const { around, width, height } = cover(wall);
    const tv = panel.getBoundingClientRect();
    const middle = { x: (tv.left + tv.width / 2 - around.left) / CELL, y: (tv.top + tv.height / 2 - around.top) / CELL };
    const reach = { x: tv.width / CELL * 0.95, y: tv.height / CELL * 1.05 };
    paint(wall, width, height, (x, y) => {
      const far = Math.hypot((x - middle.x) / reach.x, (y - middle.y) / reach.y);
      return pick(LIGHT, x, y, light * (1 - far) * 1.15);
    });
  }

  function step() {
    light += Math.sign(target - light) * Math.min(0.06, Math.abs(target - light));
    drawWall();
    frame = light === target ? 0 : requestAnimationFrame(step);
  }

  document.getElementById("scene").addEventListener("light", event => {
    target = event.detail ? 1 : 0;
    if (isCalm) light = target;
    if (!frame) frame = requestAnimationFrame(step);
  });
  new ResizeObserver(drawWall).observe(room);

  // The stripe is plain on the left and gets a little darker to the right.
  const stripe = document.getElementById("stripe");
  const STRIPE = ["", "#b0d0fa", "#a7cafa"];
  new ResizeObserver(() => {
    const { width, height } = cover(stripe);
    paint(stripe, width, height, (x, y) => pick(STRIPE, x, y, (x / width - 0.35) * 1.5));
  }).observe(stripe.parentElement);

  const night = document.getElementById("night");
  const NIGHT = ["", "#102b60", "#143472", "#193f87"];
  new ResizeObserver(() => {
    const { width, height } = cover(night);
    paint(night, width, height, (x, y) => {
      const far = Math.hypot((x - width * 0.94) / (width * 0.6), (y - height * 1.05) / (height * 0.85));
      return pick(NIGHT, x, y, (1 - far) * 1.1);
    });
  }).observe(night.parentElement);

  // The wallpaper. The laptop shows its left part and the TV the rest, as they are one desktop. It moves on the one
  // that plays sound, and is a little grey on the other one.

  const ROWS = 64;
  const PARTS = { laptop: { from: 0, width: 96 }, tv: { from: 96, width: 114 } };
  const BLUES = [[70, 135, 226], [83, 145, 232], [96, 155, 237], [112, 167, 241]];
  const GREY = [84, 112, 160];
  const GREYED = 0.32;
  const FRAME = 80;
  // It moves a little faster with each beat, and needs some time to start and to stop.
  const PULSE = { beat: 1200, rest: 0.05, peak: 0.3, fall: 4 };
  const FADE = 500;

  // Smooth noise from 0 to 1, always the same
  const LUCK = Float32Array.from({ length: 4096 }, (_, at) => {
    const value = Math.sin((at & 63) * 127.1 + (at >> 6) * 311.7) * 43758.5453;
    return value - Math.floor(value);
  });
  function noise(x, y) {
    const at = (i, j) => LUCK[(j & 63) << 6 | i & 63];
    const [left, top] = [Math.floor(x), Math.floor(y)];
    const ease = t => t * t * (3 - 2 * t);
    const [across, down] = [ease(x - left), ease(y - top)];
    const mix = (from, to, part) => from + (to - from) * part;
    return mix(mix(at(left, top), at(left + 1, top), across), mix(at(left, top + 1), at(left + 1, top + 1), across), down);
  }

  // Bent shapes, which are plain inside and dithered where they meet. `time` bends them in another way.
  function drawWallpaper(canvas, { time, speed }) {
    const colours = BLUES.map(blue => blue.map((value, i) => value + (GREY[i] - value) * GREYED * (1 - speed)));
    const { from, width } = PARTS[canvas.dataset.part];
    const context = canvas.getContext("2d");
    const image = context.createImageData(width, ROWS);
    for (let y = 0, to = 0; y < ROWS; y++) {
      for (let column = 0; column < width; column++, to += 4) {
        const x = from + column;
        const bend = noise(x / 30 + 7, y / 22 + time) * 2.4;
        const height = noise(x / 46 + bend, y / 24 + bend * 0.6) * 0.75 + noise(x / 15, y / 11 + 40 - time) * 0.25;
        const level = Math.min(0.999, Math.max(0, (height - 0.18) * 1.5)) * (BLUES.length - 1);
        const part = Math.min(1, Math.max(0, (level % 1 - 0.5) * 2 + 0.5));
        image.data.set(colours[Math.floor(level) + (isFilled(x, y, part) ? 1 : 0)], to);
        image.data[to + 3] = 255;
      }
    }
    context.putImageData(image, 0, 0);
  }

  const scene = document.getElementById("scene");
  const tv = document.getElementById("tv");
  const screens = { laptop: { time: 0, speed: 1 }, tv: { time: 0, speed: 0 } };
  let playing = null;
  let isCopy = false;
  let timer = 0;
  let last = 0;

  // The TV can show a copy of the laptop.
  const screenOf = canvas => screens[tv.contains(canvas) ? "tv" : "laptop"];
  function show() {
    for (const canvas of scene.querySelectorAll(".wallpaper")) drawWallpaper(canvas, screenOf(canvas));
  }

  function move() {
    const now = performance.now();
    const passed = Math.min(now - last, FRAME * 2);
    last = now;
    const pulse = PULSE.rest + PULSE.peak * Math.exp(-(now % PULSE.beat) / PULSE.beat * PULSE.fall);
    for (const [id, screen] of Object.entries(screens)) {
      const change = passed / FADE;
      screen.isStill = !screen.speed && id !== playing;
      screen.speed = Math.min(1, Math.max(0, screen.speed + (id === playing ? change : -change)));
      screen.time += passed / 1000 * pulse * screen.speed;
    }
    for (const canvas of scene.querySelectorAll(".wallpaper")) {
      const screen = screenOf(canvas);
      if (!screen.isStill) drawWallpaper(canvas, screen);
    }
  }

  // `id` is the screen that plays sound, or null.
  function play(id, isMirror) {
    playing = id;
    if (isMirror && !isCopy) screens.tv.time = screens.laptop.time;
    isCopy = isMirror;
    if (isCalm) for (const name in screens) screens[name].speed = name === id ? 1 : 0;
    show();
  }

  if (!isCalm) {
    new IntersectionObserver(([entry]) => {
      clearInterval(timer);
      if (entry.isIntersecting) timer = setInterval(move, FRAME);
    }).observe(scene);
  }

  window.Wallpaper = { play, html: part => `<canvas class="wallpaper" data-part="${part}" width="${PARTS[part].width}" height="${ROWS}"></canvas>` };

  // Squares have a whole number of pixels, and cover the screen.
  new ResizeObserver(() => {
    const cell = Math.ceil(tv.clientHeight * devicePixelRatio / ROWS) / devicePixelRatio;
    document.documentElement.style.setProperty("--cell", `${cell}px`);
  }).observe(tv);
}
