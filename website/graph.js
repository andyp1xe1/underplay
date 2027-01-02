// The crates as a map. Each part is a region that touches the ones it exchanges data with, and the program takes
// the regions of the parts that it replaces. One Game of Life covers the map: it grows where the data begin, and
// a current carries it to the television. Each way to combine the crates is an example in the repository.
{
  const GIT = "https://github.com/andyp1xe1/underplay";
  const CELL = 4;
  // Height of a line below a name
  const LINE = 22;
  const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const tall = matchMedia("(max-width: 460px)");
  const broad = matchMedia("(max-width: 640px)");
  const medium = matchMedia("(max-width: 960px)");
  const { isFilled, pick } = window.Dither;

  const WAYS = {
    screen: {
      crates: ["underplay"],
      program: ["Calls show()"],
      replaces: [],
      code: `let (tv, steps) = show(
    &receiver,
    Source::Virtual,
    Options::default(),
)?;`,
    },
    pictures: {
      crates: ["underplay"],
      program: ["Provides frames and sound"],
      replaces: ["source"],
      code: `let (app, mut video, mut sound) = from_app(&first);
let (tv, steps) = show(
    &receiver,
    Source::App(app),
    Options::default(),
)?;
// When it is showing
video.push(&frame, Instant::now())?;
sound.push(&samples, Instant::now())?;`,
    },
    encoder: {
      crates: ["underplay-send"],
      program: ["Provides H.264 and sound"],
      replaces: ["source", "encode"],
      code: `for step in connect(&receiver, Options::default())? {
    if let Step::Connected(session, mut video, mut sound) = step {
        video.send(&h264, time)?;
        sound.send(&samples, time)?; // 44.1 kHz stereo
    }
}`,
    },
  };

  // The colours of a region, of cells that died, and of living cells, and the one of its name
  const COLOURS = {
    program: ["#ffa48e", "#fc967f", "#f2806a", "#4a1420"],
    source: ["#bcd9fc", "#aacefb", "#8dbdf8", "#10203f"],
    encode: ["#86b7f7", "#76abf4", "#5c98ec", "#10203f"],
    send: ["#3474d6", "#4280de", "#5f97ea", "#ffffff"],
    tv: ["#16387a", "#ffc6a2", "#ffd8b6", "#4a1420"],
  };
  const FILM = {
    sky: ["#f8957f", "#ffa78f", "#ffbd9f", "#ffd0ae"], sun: ["#ffe9cf", "#ffddb0"],
    hills: [["#f58670", "#ea7466"], ["#dc6862", "#cd5a5e"], ["#bd525c", "#ab4859"]],
  };
  // How lively each region is. Below about 0.07, life slowly comes to rest.
  const LUCK = { program: 0.02, source: 0.025, encode: 0.06, send: 0.055, tv: 0 };

  const NAMES = { program: "Your program", source: "underplay-source", encode: "underplay-encode", send: "underplay-send", tv: "TV" };
  // Lines below the name of the region under the pointer. Those of the program are in `WAYS`.
  const ABOUT = {
    source: ["Captures screens, windows and sound", "Can add a virtual screen and speaker"],
    encode: ["Encodes H.264 on the GPU"],
    send: ["Finds receivers, pairs with them", "and streams over AirPlay"],
    tv: ["Apple TV, AirPlay TV or Mac"],
  };

  // All numbers are squares. The data go to the right, or down on a narrow screen. `borders` are where the source,
  // the encoder, the sender and the television begin. Across, the encoder ends at `encoder`, where the source goes
  // past it to the sender, and the television ends at `tv`.
  const WIDE = { isDown: false, size: [316, 104], borders: [78, 116, 198, 236], encoder: 68, tv: 72, text: 22 };
  const MEDIUM = { isDown: false, size: [224, 112], borders: [62, 80, 144, 166], encoder: 72, tv: 74, text: 22 };
  const BROAD = { isDown: true, size: [132, 172], borders: [36, 66, 104, 136], encoder: 92, tv: 200, text: 22 };
  const TALL = { isDown: true, size: [90, 172], borders: [36, 66, 104, 136], encoder: 64, tv: 200, text: 22 };

  // Borders bend a little, in steps of a cell.
  const bend = (at, shift) => 2 * Math.round(1.6 * Math.sin(at * 0.11 + shift) + 0.7 * Math.sin(at * 0.23 + shift * 2));

  function regionAt(x, y) {
    const [along, across] = plan.isDown ? [y, x] : [x, y];
    const [source, encode, send, tv] = plan.borders.map((border, index) => border + bend(across, index * 1.9));
    if (along < source) return "program";
    if (along >= tv && across < plan.tv + bend(along, 3)) return "tv";
    const isPast = across >= plan.encoder + bend(along, 0.6);
    const crate = along < encode || along < send && isPast ? "source" : along < send ? "encode" : "send";
    return way.replaces.includes(crate) ? "program" : crate;
  }

  const graph = document.getElementById("graph");
  const add = document.getElementById("way-add");
  const code = document.getElementById("way-code");
  const canvas = document.createElement("canvas");
  const below = document.createElement("canvas");
  let way, plan, world;

  function fill(context, x, y, width, height, colour) {
    context.fillStyle = colour;
    context.fillRect(x, y, width, height);
  }

  const wave = (x, base, size, speed, shift) => base + size * Math.sin(x * speed + shift);

  // Life

  const SIZE = 2;
  const PARTS = Object.keys(COLOURS);
  // The region of each cell
  let parts;

  // Changes where cells can live. Those that are in a place that remains stay alive.
  function settle() {
    const before = world;
    const [width, height] = plan.size;
    world = window.Life.create(width / SIZE, height / SIZE);
    parts = new Uint8Array(world.cells.length);
    const first = plan.borders[way.replaces.length ? way.replaces.includes("encode") ? 2 : 1 : 0];
    parts.forEach((_, at) => {
      const x = at % world.columns * SIZE;
      const y = Math.floor(at / world.columns) * SIZE;
      const id = regionAt(x, y);
      parts[at] = PARTS.indexOf(id);
      world.areas[at] = 1;
      world.luck[at] = LUCK[id];
      // Life begins in the source, and in the program. It is calm in the first half of the program.
      world.springs[at] = id === "program" || id === "source" ? 1 : 0;
      const isStill = (plan.isDown ? y : x) < first / 2;
      if (!isStill) world[plan.isDown ? "flowY" : "flowX"][at] = 1;
    });
    if (before?.columns === world.columns) {
      world.time = before.time;
      world.areas.forEach((area, at) => {
        if (!area) return;
        world.warmth[at] = before.warmth[at];
        world.cells[at] = before.cells[at];
      });
    } else {
      // The page opens with a world that began at random and has been alive for a while.
      world.areas.forEach((area, at) => { world.cells[at] = area && Math.random() < 0.3 ? 1 : 0; });
      for (let i = 0; i < 150; i++) window.Life.step(world);
    }
  }

  function drawLife(context) {
    const { columns, areas, cells, warmth } = world;
    warmth.forEach((warm, at) => {
      if (warm < 0.06 || !areas[at]) return;
      const [, trail, alive] = COLOURS[PARTS[parts[at]]];
      const left = at % columns * SIZE;
      const top = Math.floor(at / columns) * SIZE;
      if (cells[at]) return fill(context, left, top, SIZE, SIZE, alive);
      for (let j = 0; j < SIZE; j++) for (let i = 0; i < SIZE; i++) if (isFilled(left + i, top + j, warm)) fill(context, left + i, top + j, 1, 1, trail);
    });
  }

  function film(across, down, x, y, shape) {
    for (let i = FILM.hills.length - 1; i >= 0; i--) {
      const crest = wave(across, [0.58, 0.73, 0.88][i], [0.09, 0.06, 0.04][i], [5.2, 6.4, 4.2][i], [2.4, 0.2, 3.6][i]);
      if (down >= crest) return pick(FILM.hills[i], x, y, (down - crest) * 3.4);
    }
    if (Math.hypot((across - 0.6) * shape, down - 0.36) < 0.2) return pick(FILM.sun, x, y, (down - 0.25) * 2.4);
    return pick(FILM.sky, x, y, down * 1.5);
  }

  function drawMap(context) {
    const [width, height] = plan.size;
    const start = plan.borders[3] - 4;
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const id = regionAt(x - x % SIZE, y - y % SIZE);
        // The television shows a film.
        const colour = id !== "tv" ? COLOURS[id][0]
          : plan.isDown ? film(x / width, (y - start) / (height - start), x, y, width / (height - start)) : film((x - start) / (width - start), y / (plan.tv + 4), x, y, (width - start) / (plan.tv + 4));
        fill(context, x, y, 1, 1, colour);
      }
    }
  }

  // The region under the pointer stays as it is, and the others get lighter.
  const LIGHTER = 0.62;
  const shades = PARTS.map(() => ({ mask: document.createElement("canvas"), level: 0 }));
  let pointed = -1;
  let fading = 0;

  function drawMasks() {
    shades.forEach(({ mask }, part) => {
      [mask.width, mask.height] = plan.size;
      const context = mask.getContext("2d");
      parts.forEach((found, at) => {
        if (found === part) fill(context, at % world.columns * SIZE, Math.floor(at / world.columns) * SIZE, SIZE, SIZE, "#ffffff");
      });
    });
  }

  function fade() {
    let isDone = true;
    shades.forEach((shade, part) => {
      const target = pointed >= 0 && part !== pointed ? LIGHTER : 0;
      const step = isCalm ? 1 : 0.07;
      shade.level += Math.sign(target - shade.level) * Math.min(step, Math.abs(target - shade.level));
      if (shade.level !== target) isDone = false;
    });
    render();
    fading = isDone ? 0 : requestAnimationFrame(fade);
  }

  function highlight(part) {
    if (part === pointed) return;
    pointed = part;
    for (const label of graph.querySelectorAll("g")) {
      label.classList.toggle("open", label.dataset.id === PARTS[part]);
      label.classList.toggle("lighter", part >= 0 && label.dataset.id !== PARTS[part]);
    }
    if (!fading) fading = requestAnimationFrame(fade);
  }

  function render() {
    const context = canvas.getContext("2d");
    context.clearRect(0, 0, canvas.width, canvas.height);
    context.drawImage(below, 0, 0);
    drawLife(context);
    for (const { mask, level } of shades) {
      if (!level) continue;
      context.globalAlpha = level;
      context.drawImage(mask, 0, 0);
    }
    context.globalAlpha = 1;
  }

  // The name of each region with its middle, which is the middle of all places with much space around the name.
  function places() {
    const { columns, rows } = world;
    const isIn = (part, x, y) => x >= 0 && y >= 0 && x < columns && y < rows && parts[y * columns + x] === part;
    return PARTS.flatMap((id, part) => {
      const long = Math.ceil(NAMES[id].length * plan.text * 0.148 / 2 / SIZE);
      const fits = (x, y, space) => {
        for (let i = -long - space; i <= long + space; i++) if (!isIn(part, x + i, y - 2 - space) || !isIn(part, x + i, y + 2 + space)) return false;
        for (let j = -2 - space; j <= 2 + space; j++) if (!isIn(part, x - long - space, y + j) || !isIn(part, x + long + space, y + j)) return false;
        return true;
      };
      const found = [];
      for (let y = 0; y < rows; y++) {
        for (let x = 0; x < columns; x++) {
          let space = 0;
          while (fits(x, y, space)) space++;
          if (space) found.push([x, y, space]);
        }
      }
      if (!found.length) return [];
      const most = Math.max(...found.map(place => place[2]));
      const best = found.filter(place => place[2] > most / 2);
      const middle = axis => (best.reduce((sum, place) => sum + place[axis], 0) / best.length + 0.5) * SIZE;
      return [[id, middle(0), middle(1)]];
    });
  }

  const TOKENS = /(\/\/.*)|("[^"]*")|\b(let|mut|for|in|if)\b|\b([A-Z]\w*)|\b(\w+)(?=\()/g;
  const colour = text => text.replace(/&/g, "&amp;").replace(TOKENS, (all, comment, string, keyword, type) =>
    comment ? `<s>${all}</s>` : string ? `<q>${all}</q>` : keyword ? `<i>${all}</i>` : type ? `<em>${all}</em>` : `<b>${all}</b>`);

  function draw() {
    way = WAYS[document.querySelector("[name=way]:checked").value];
    plan = tall.matches ? TALL : broad.matches ? BROAD : medium.matches ? MEDIUM : WIDE;
    for (const layer of [canvas, below]) [layer.width, layer.height] = plan.size;
    drawMap(below.getContext("2d"));
    settle();
    drawMasks();
    const names = places();
    render();
    const text = names.map(([id, x, y]) => {
      const lines = ABOUT[id] ?? way.program;
      const up = lines.length * LINE / 2;
      const about = lines.map((line, index) => `<text class="about" y="${26 + index * LINE - up}">${line}</text>`).join("");
      const ground = id === "tv" ? "#ffc4a3" : COLOURS[id][0];
      // The rectangle below the text covers whole cells.
      const cell = SIZE * CELL;
      const half = Math.max(NAMES[id].length * plan.text, ...lines.map(line => line.length * 16)) * 0.58 / 2 + 12;
      // The lines stay inside the map.
      const left = Math.max(half, Math.min(plan.size[0] * CELL - half, x * CELL));
      const top = y * CELL;
      const startX = Math.floor((left - half) / cell) * cell;
      const startY = Math.floor((top - up - 20) / cell) * cell;
      const width = Math.ceil((left + half) / cell) * cell - startX;
      const height = Math.ceil((top + up + 20) / cell) * cell - startY;
      return `<g data-id="${id}" transform="translate(${left} ${top})" fill="${COLOURS[id][3]}" stroke="${ground}">
        <rect x="${startX - left}" y="${startY - top}" width="${width}" height="${height}" fill="${ground}" stroke="none"/>
        <text class="name" style="--up: ${-up}px" font-size="${plan.text}">${NAMES[id]}</text>${about}</g>`;
    }).join("");
    graph.innerHTML = `<svg viewBox="0 0 ${plan.size[0] * CELL} ${plan.size[1] * CELL}" role="img" aria-label="${names.map(([id]) => `${NAMES[id]}: ${(ABOUT[id] ?? way.program).join(" ")}.`).join(" ")}">${text}</svg>`;
    graph.prepend(canvas);
    pointed = -1;
    if (!fading) fading = requestAnimationFrame(fade);
    add.innerHTML = `<u></u><b>cargo</b> add <i>--git</i> <q>${GIT}</q> ${way.crates.join(" ")}`;
    code.innerHTML = colour(way.code);
  }

  document.getElementById("ways").addEventListener("change", draw);
  for (const query of [tall, broad, medium]) query.addEventListener("change", draw);
  draw();

  // The mouse leaves cells where it moves, and a click adds a pattern that grows for a long time. The current
  // takes them along.
  const GROWS = [[1, 0], [2, 0], [0, 1], [1, 1], [1, 2]];
  let last = null;

  function locate(event) {
    const box = canvas.getBoundingClientRect();
    return [(event.clientX - box.left) / box.width * canvas.width, (event.clientY - box.top) / box.height * canvas.height];
  }

  const find = ([x, y]) => [Math.floor(x / SIZE), Math.floor(y / SIZE)];

  function partAt(event) {
    const [x, y] = find(locate(event));
    return x >= 0 && y >= 0 && x < world.columns && y < world.rows ? parts[y * world.columns + x] : -1;
  }

  graph.addEventListener("pointerdown", event => {
    if (event.button !== 0) return;
    const point = locate(event);
    const [x, y] = find(point);
    for (const [i, j] of GROWS) window.Life.put(world, x + i - 1, y + j - 1);
    render();
  });
  graph.addEventListener("pointermove", event => {
    // A finger scrolls the page.
    if (event.pointerType !== "mouse") return;
    highlight(partAt(event));
    const point = locate(event);
    // Cells would stay forever in a still picture.
    if (!last || isCalm) return last = point;
    const count = Math.ceil(Math.hypot(point[0] - last[0], point[1] - last[1]) / SIZE);
    for (let n = 1; n <= count; n++) {
      const [x, y] = find(last.map((from, axis) => from + (point[axis] - from) * n / count));
      for (let j = -1; j <= 1; j++) for (let i = -1; i <= 1; i++) if (Math.random() < 0.3) window.Life.put(world, x + i, y + j);
    }
    last = point;
    render();
  });
  function leave() {
    last = null;
    highlight(-1);
  }
  graph.addEventListener("pointerleave", event => { if (event.pointerType === "mouse") leave(); });
  // On a touch screen, a tap highlights until the next tap somewhere else.
  addEventListener("pointerdown", event => { if (event.pointerType !== "mouse") highlight(graph.contains(event.target) ? partAt(event) : -1); });

  let timer = 0;
  if (!isCalm) {
    new IntersectionObserver(([entry]) => {
      clearInterval(timer);
      if (entry.isIntersecting) timer = setInterval(() => { window.Life.step(world); render(); }, 170);
    }).observe(graph);
  }
}
