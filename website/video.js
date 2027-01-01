// The video in the window that goes to the TV: a Game of Life that looks like the program in `graph.js`. All
// places that show it play the same picture.
{
  const COLUMNS = 32;
  const ROWS = 18;
  // Cells outside the picture. Life begins there and drifts in, so the picture is never empty.
  const LEFT = 32;
  const TOP = 6;
  // Squares on each side of a cell, and pixels on each side of a square
  const SIZE = 2;
  const SCALE = 12;
  const STEP = 170;
  const [GROUND, TRAIL, LIVING] = ["#ffa48e", "#fc967f", "#f2806a"];
  const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const scene = document.getElementById("scene");

  const world = Life.create(LEFT + COLUMNS, TOP + ROWS + TOP);
  world.areas.fill(1);
  world.springs.fill(1);
  world.luck.fill(0.03);
  world.flowX.fill(1);
  world.cells.forEach((_, at) => { if (Math.random() < 0.25) world.cells[at] = 1; });
  for (let i = 0; i < 40; i++) Life.step(world);

  const picture = document.createElement("canvas");
  picture.width = COLUMNS * SIZE;
  picture.height = ROWS * SIZE;

  function drawPicture() {
    const context = picture.getContext("2d");
    for (let y = 0; y < picture.height; y++) {
      for (let x = 0; x < picture.width; x++) {
        const at = (TOP + Math.floor(y / SIZE)) * world.columns + LEFT + Math.floor(x / SIZE);
        context.fillStyle = world.cells[at] ? LIVING : Dither.isFilled(x, y, world.warmth[at]) ? TRAIL : GROUND;
        context.fillRect(x, y, 1, 1);
      }
    }
  }

  function show() {
    for (const canvas of scene.querySelectorAll(".video")) {
      const context = canvas.getContext("2d");
      context.imageSmoothingEnabled = false;
      context.drawImage(picture, 0, 0, canvas.width, canvas.height);
    }
  }

  // As in `graph.js`, the mouse leaves cells where it moves, and a click adds a pattern that grows for a long time.
  const GROWS = [[1, 0], [2, 0], [0, 1], [1, 1], [1, 2]];
  let last = null;

  function find(event) {
    const bounds = event.target.getBoundingClientRect();
    return [(event.clientX - bounds.left) / bounds.width * COLUMNS, (event.clientY - bounds.top) / bounds.height * ROWS];
  }
  const put = (x, y) => Life.put(world, LEFT + Math.floor(x), TOP + Math.floor(y));

  function refresh() {
    drawPicture();
    show();
  }

  scene.addEventListener("pointerdown", event => {
    if (event.button !== 0 || !event.target.matches(".video")) return;
    const [x, y] = find(event);
    for (const [i, j] of GROWS) put(x + i - 1, y + j - 1);
    refresh();
  });
  scene.addEventListener("pointermove", event => {
    if (event.pointerType !== "mouse" || !event.target.matches(".video")) return last = null;
    const point = find(event);
    // Cells would stay forever in a still picture.
    if (!last || isCalm) return last = point;
    const count = Math.ceil(Math.hypot(point[0] - last[0], point[1] - last[1]));
    for (let n = 1; n <= count; n++) {
      const [x, y] = last.map((from, axis) => from + (point[axis] - from) * n / count);
      for (let j = -1; j <= 1; j++) for (let i = -1; i <= 1; i++) if (Math.random() < 0.3) put(x + i, y + j);
    }
    last = point;
    refresh();
  });
  scene.addEventListener("pointerleave", () => { last = null; });

  drawPicture();
  if (!isCalm) {
    let timer = 0;
    new IntersectionObserver(([entry]) => {
      clearInterval(timer);
      if (entry.isIntersecting) timer = setInterval(() => { Life.step(world); refresh(); }, STEP);
    }).observe(scene);
  }

  window.Video = { show, html: `<canvas class="video" width="${picture.width * SCALE}" height="${picture.height * SCALE}"></canvas>` };
}
