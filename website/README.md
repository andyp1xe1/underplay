# Website

A static page without a build step. To see it, run this command and open <http://localhost:8080>.

```sh
python3 -m http.server -d website 8080
```

It is at <https://underplay.chillguys.studio>, as a Cloudflare Worker with only static files. To publish it, run
this command in this directory. `.assetsignore` lists the files that are not published.

```sh
npx wrangler deploy
```

| File        | Contents                                                              |
| ----------- | --------------------------------------------------------------------- |
| `index.html`| Text of the page                                                      |
| `style.css` | Styles of the page, the laptop, the TV and the demo                   |
| `scene.js`  | The demo: a small version of the application, and the TV it controls   |
| `dither.js` | Dithering: the light on the walls and the wallpaper                   |
| `video.js`  | The video in the window that goes to the TV, a Game of Life           |
| `graph.js`  | The crates as a map of regions, with code for each way to use them     |
| `life.js`   | The Game of Life that runs on the map and in the video                |
| `fonts`     | IBM Plex Mono, under the SIL Open Font License                    |

The demo has the texts, sizes and colors of `apps/desktop/qml`, without its settings. Below 1200 pixels,
there is no laptop, and the demo shows only the application and the TV.

The code in `graph.js` is a short form of the examples `tv`, `pictures` and `cast` in `crates`.
