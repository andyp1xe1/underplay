// Conway's Game of Life in a world with a current, which carries what lives in one part into the next.
// `graph.js` and `video.js` decide where cells can live and where the current goes.
{
  const FADE = 0.86;
  // How often a dead cell is born at a spring where it has been quiet, next to a living cell and alone
  const SPRING = { near: 0.08, alone: 0.004 };

  function create(columns, rows) {
    const make = Type => new Type(columns * rows);
    return {
      columns, rows, time: 0,
      // 1 where cells can live
      areas: make(Uint8Array),
      // Current, and the number of steps in which it moves by one cell
      flowX: make(Int8Array), flowY: make(Int8Array), pace: make(Uint8Array).fill(4),
      // How often a dead cell with two neighbours is born, which keeps the world from coming to rest
      luck: make(Float32Array),
      // Where new life begins by itself
      springs: make(Uint8Array),
      cells: make(Uint8Array),
      // 1 for a living cell, and less the longer it is dead
      warmth: make(Float32Array),
    };
  }

  function evolve(world) {
    const { columns, rows, areas, springs, luck, cells, warmth } = world;
    const next = new Uint8Array(cells.length);
    for (let y = 0; y < rows; y++) {
      for (let x = 0; x < columns; x++) {
        const at = y * columns + x;
        if (!areas[at]) continue;
        let around = 0;
        for (let j = Math.max(0, y - 1); j <= Math.min(rows - 1, y + 1); j++) {
          for (let i = Math.max(0, x - 1); i <= Math.min(columns - 1, x + 1); i++) {
            const other = j * columns + i;
            if (cells[other] && other !== at) around++;
          }
        }
        const chance = around === 2 ? luck[at] : around < 2 && springs[at] && warmth[at] < 0.02 ? around ? SPRING.near : SPRING.alone : 0;
        const isLucky = chance > 0 && Math.random() < chance;
        next[at] = around === 3 || around === 2 && cells[at] || isLucky ? 1 : 0;
      }
    }
    world.cells = next;
  }

  function carry(world) {
    const { columns, rows, areas, flowX, flowY, pace, cells } = world;
    const next = cells.slice();
    for (let y = 0; y < rows; y++) {
      for (let x = 0; x < columns; x++) {
        const at = y * columns + x;
        if (!areas[at] || !flowX[at] && !flowY[at] || world.time % pace[at]) continue;
        const fromX = x - flowX[at];
        const fromY = y - flowY[at];
        const from = fromY * columns + fromX;
        const isInside = fromX >= 0 && fromY >= 0 && fromX < columns && fromY < rows;
        next[at] = isInside ? cells[from] : 0;
      }
    }
    world.cells = next;
  }

  function step(world) {
    world.time++;
    evolve(world);
    carry(world);
    world.cells.forEach((cell, at) => { world.warmth[at] = cell ? 1 : world.warmth[at] * FADE; });
  }

  function put({ columns, rows, areas, cells, warmth }, x, y) {
    const at = y * columns + x;
    if (x >= 0 && y >= 0 && x < columns && y < rows && areas[at]) cells[at] = warmth[at] = 1;
  }

  window.Life = { create, step, put };
}
